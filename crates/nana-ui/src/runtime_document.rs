//! Retained runtime document forwarding to `nana-ui-headless`.

pub use nana_ui_headless::runtime_document::{RuntimeDocument, RuntimeFrameUpdate};

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_runtime::view::{entity_ref, widget, with_refs};
    use nana_ui_runtime::{
        ComputedStyle, DocumentId, LayoutViewport, StableNodeId, Text, TextContent, TextMetrics,
    };
    use nana_ui_shell::view::DesktopShellElExt as _;
    use nana_ui_shell::{DesktopShell, SidebarFrame};

    #[test]
    fn switching_inspector_slot_settles_within_frame_budget() {
        struct TestShaper;
        impl nana_ui_runtime::TextShaper for TestShaper {
            fn shape(
                &mut self,
                _id: StableNodeId,
                text: &TextContent,
                _style: &ComputedStyle,
                constraints: nana_ui_runtime::TextShapeConstraints,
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

    #[test]
    fn multi_pass_flush_updates_the_hit_index_once() {
        struct TestShaper;
        impl nana_ui_runtime::TextShaper for TestShaper {
            fn shape(
                &mut self,
                _id: StableNodeId,
                text: &TextContent,
                _style: &ComputedStyle,
                constraints: nana_ui_runtime::TextShapeConstraints,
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
        let (_, inspector) = runtime
            .context_mut()
            .mount_view_root(document, || {
                let inspector = entity_ref::<Text>();
                let view = widget(DesktopShell::new())
                    .navigation(widget(SidebarFrame::new()))
                    .primary(widget(Text::new("stage")))
                    .inspector(widget(Text::new("inspector")).entity_ref(inspector));
                with_refs(view, inspector)
            })
            .unwrap();

        let first = runtime
            .flush(LayoutViewport::new(1280.0, 720.0), &mut TestShaper)
            .unwrap();
        let built = hit_entries_built(&runtime);
        let live = runtime.context().world().len();

        assert!(first.passes > 1, "expected a multi-pass settle");
        assert_eq!(first.scene.updated_nodes, runtime.scene().node_count());
        assert_eq!(
            first.scene.rebuilt_primitives,
            runtime.scene().primitive_count()
        );
        assert!(
            built <= live,
            "{} passes built {built} hit entries for {live} nodes",
            first.passes
        );

        let mut retype = nana_ui_runtime::MutationQueue::new();
        retype.set_text(
            inspector.stable_id(),
            TextContent {
                value: "inspector pane".into(),
            },
        );
        runtime.context_mut().commit_mutations(retype).unwrap();
        runtime
            .flush(LayoutViewport::new(1280.0, 720.0), &mut TestShaper)
            .unwrap();
        let edit_built = hit_entries_built(&runtime);
        assert!(
            edit_built < live,
            "one leaf edit built {edit_built} hit entries for {live} nodes; expected a patch, not a rebuild"
        );
    }

    fn hit_entries_built(runtime: &RuntimeDocument) -> usize {
        runtime
            .context()
            .world()
            .last_work_counters()
            .hit_test_nodes_rebuilt
            .unwrap_or_default()
    }
}
