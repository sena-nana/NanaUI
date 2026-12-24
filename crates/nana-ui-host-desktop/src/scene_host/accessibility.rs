//! Scene host accessibility coordination.

use super::*;

/// One unpresented batch can stay incremental. Multiple batches may contain
/// intermediate parent removal/reparenting, so publish the final tree instead
/// of discarding a batch or guessing how to combine their tombstones.
#[derive(Default)]
pub(super) enum PendingAccessibility {
    #[default]
    None,
    Delta(nana_ui_runtime::AccessibilityDelta),
    Snapshot,
}

impl PendingAccessibility {
    pub(super) fn stage(&mut self, delta: nana_ui_runtime::AccessibilityDelta) {
        if delta.updated.is_empty() && delta.removed.is_empty() {
            return;
        }
        *self = match self {
            Self::None => Self::Delta(delta),
            Self::Delta(_) | Self::Snapshot => Self::Snapshot,
        };
    }

    #[cfg(not(target_os = "android"))]
    fn take_for_publication(&mut self) -> (Option<AccessibilityUpdate>, bool) {
        match std::mem::take(self) {
            Self::None => (None, false),
            Self::Delta(delta) => (Some(AccessibilityUpdate::Delta(delta)), false),
            Self::Snapshot => (None, true),
        }
    }
}

#[cfg(all(test, not(target_os = "android")))]
mod pending_tests {
    use super::*;
    use nana_ui_runtime::{
        AccessibilityDelta, AccessibilityState, DocumentId, LayoutBox, MutationQueue, NodeKind,
        UiWorld,
    };

    fn commit(world: &mut UiWorld, queue: MutationQueue) -> AccessibilityDelta {
        world.commit(queue).unwrap();
        let work = world.take_system_work();
        world.resolve_styles(&work.style).unwrap();
        world.project_accessibility_delta(&work)
    }

    #[test]
    fn first_publication_rebuilds_the_base_missing_from_a_partial_delta() {
        let document = DocumentId::new(1).unwrap();
        let id = |value| StableNodeId::new(value).unwrap();
        let mut world = UiWorld::new();
        let mut initial = MutationQueue::new();
        for value in [1, 2] {
            initial.create(id(value), document, NodeKind::Element { tag: "div".into() });
            initial.write_layout(
                id(value),
                LayoutBox {
                    width: 100.0,
                    height: 20.0,
                    ..Default::default()
                },
            );
        }
        initial.insert(id(1), id(2), None);
        commit(&mut world, initial); // Application already consumed initial work.
        let mut edit = MutationQueue::new();
        edit.set_accessibility(
            id(2),
            AccessibilityState {
                label: Some("Latest".into()),
                ..Default::default()
            },
        );
        let delta = AccessibilityUpdate::Delta(commit(&mut world, edit));
        let expected = world.project_accessibility(document);
        assert_eq!(expected.len(), 2);
        for from_program in [false, true] {
            let snapshots = std::cell::Cell::new(0);
            let update = next_accessibility_update(
                (!from_program).then(|| delta.clone()),
                from_program.then(|| delta.clone()),
                false,
                None,
                Some(world.generation()),
                || {
                    snapshots.set(snapshots.get() + 1);
                    world.project_accessibility(document)
                },
            );
            assert_eq!(
                update,
                Some(AccessibilityUpdate::Full {
                    generation: Some(world.generation()),
                    nodes: expected.clone()
                })
            );
            assert_eq!(snapshots.get(), 1);
        }
    }

    #[test]
    fn first_publication_accepts_an_explicit_complete_source_without_reprojection() {
        let full = AccessibilityUpdate::Full {
            generation: Some(3),
            nodes: Vec::new(),
        };
        assert_eq!(
            next_accessibility_update(None, Some(full.clone()), false, None, Some(3), || panic!(
                "explicit full source already contains the base tree"
            )),
            Some(full)
        );
    }

    #[test]
    fn retries_publish_all_committed_changes_from_one_final_snapshot() {
        let document = DocumentId::new(1).unwrap();
        let id = |value| StableNodeId::new(value).unwrap();
        let create = |queue: &mut MutationQueue, value| {
            queue.create(id(value), document, NodeKind::Element { tag: "div".into() });
            queue.write_layout(
                id(value),
                LayoutBox {
                    width: 100.0,
                    height: 20.0,
                    ..Default::default()
                },
            );
            if value != 1 {
                queue.insert(id(1), id(value), None);
            }
        };
        let mut world = UiWorld::new();
        let mut initial = MutationQueue::new();
        create(&mut initial, 1);
        create(&mut initial, 2);
        commit(&mut world, initial);
        let published_generation = world.generation();

        let mut pending = PendingAccessibility::default();
        let mut added = MutationQueue::new();
        create(&mut added, 3);
        pending.stage(commit(&mut world, added));
        // Surface acquisition/encoding did not complete, so nothing is drained.
        let mut edited = MutationQueue::new();
        edited.set_accessibility(
            id(2),
            AccessibilityState {
                label: Some("Latest".into()),
                ..Default::default()
            },
        );
        pending.stage(commit(&mut world, edited));
        pending.stage(AccessibilityDelta {
            generation: world.generation(),
            updated: vec![],
            removed: vec![],
        });

        let (queued, resnapshot) = pending.take_for_publication();
        let snapshots = std::cell::Cell::new(0);
        let Some(AccessibilityUpdate::Full { generation, nodes }) = next_accessibility_update(
            queued,
            None,
            resnapshot,
            Some(published_generation),
            Some(world.generation()),
            || {
                snapshots.set(snapshots.get() + 1);
                world.project_accessibility(document)
            },
        ) else {
            panic!("both unpresented transactions must reach the native tree")
        };
        assert_eq!(snapshots.get(), 1);
        assert_eq!(generation, Some(world.generation()));
        assert!(nodes.iter().any(|node| node.id == id(3)));
        assert_eq!(
            nodes
                .iter()
                .find(|node| node.id == id(2))
                .unwrap()
                .label
                .as_deref(),
            Some("Latest")
        );
        assert_eq!(nodes, world.project_accessibility(document));
        assert_eq!(pending.take_for_publication(), (None, false));
    }

    #[test]
    fn idle_retries_preserve_a_single_delta_and_targets_remain_independent() {
        let delta = |generation| AccessibilityDelta {
            generation,
            updated: vec![],
            removed: vec![StableNodeId::new(generation).unwrap()],
        };
        let mut first = PendingAccessibility::default();
        let mut second = PendingAccessibility::default();
        first.stage(delta(1));
        second.stage(delta(1));
        for generation in 2..=100 {
            first.stage(delta(generation));
            second.stage(AccessibilityDelta {
                generation: 1,
                updated: vec![],
                removed: vec![],
            });
        }
        assert_eq!(first.take_for_publication(), (None, true));
        assert_eq!(
            second.take_for_publication(),
            (Some(AccessibilityUpdate::Delta(delta(1))), false)
        );
        first.stage(delta(101));
        assert_eq!(
            first.take_for_publication(),
            (Some(AccessibilityUpdate::Delta(delta(101))), false)
        );
    }
}

impl<Program: RuntimeProgram> WindowManager<Program> {
    pub(super) fn is_accessibility_activated(&self, id: WindowId) -> bool {
        #[cfg(not(target_os = "android"))]
        {
            self.window_contexts
                .get(&id)
                .and_then(|host| host.accessibility.as_ref())
                .is_some_and(HostedAccessibility::is_activated)
        }
        #[cfg(target_os = "android")]
        {
            let _ = id;
            false
        }
    }

    #[cfg(not(target_os = "android"))]
    pub(super) fn take_accessibility_actions(
        &self,
        id: WindowId,
    ) -> Vec<nana_ui_runtime::AccessibilityActionRequest> {
        self.window_contexts
            .get(&id)
            .and_then(|host| host.accessibility.as_ref())
            .map_or_else(Vec::new, HostedAccessibility::take_actions)
    }
    #[cfg(not(target_os = "android"))]
    pub(super) fn synchronize_accessibility(&mut self, id: WindowId) {
        let scale_factor = self.scale_factor(id);
        let Some((scale_factor_changed, projector_generation, pending, resnapshot)) = ({
            let Some(host) = self.window_contexts.get_mut(&id) else {
                return;
            };
            let Some(accessibility) = host.accessibility.as_ref() else {
                return;
            };
            if !accessibility.is_activated() {
                let _ = host.accessibility_pending.take_for_publication();
                None
            } else {
                let (scale_factor_changed, projector_generation) =
                    accessibility.sync_state(scale_factor);
                let (pending, resnapshot) = host.accessibility_pending.take_for_publication();
                Some((
                    scale_factor_changed,
                    projector_generation,
                    pending,
                    resnapshot,
                ))
            }
        }) else {
            let _ = self.program.take_accessibility_update(id);
            return;
        };
        let program = self.program.take_accessibility_update(id);
        let world_generation = accessibility_world_generation(&mut self.program, id);
        let Some(update) = next_accessibility_update(
            pending,
            program,
            scale_factor_changed || resnapshot,
            projector_generation,
            world_generation,
            || accessibility_snapshot(&mut self.program, id),
        ) else {
            return;
        };
        if let Some(accessibility) = self
            .window_contexts
            .get_mut(&id)
            .and_then(|host| host.accessibility.as_mut())
        {
            accessibility.synchronize(update, scale_factor);
        }
    }
    pub(super) fn accessibility_pending_mut(
        &mut self,
        id: WindowId,
    ) -> Option<&mut PendingAccessibility> {
        self.window_contexts
            .get_mut(&id)
            .map(|host| &mut host.accessibility_pending)
    }
    #[cfg(not(target_os = "android"))]
    pub(super) fn accessibility_mut(&mut self, id: WindowId) -> Option<&mut HostedAccessibility> {
        self.window_contexts
            .get_mut(&id)
            .and_then(|host| host.accessibility.as_mut())
    }
}

#[cfg(not(target_os = "android"))]
pub(super) fn create_window_accessibility(
    window: &Arc<dyn winit::window::Window>,
    interactive: bool,
) -> HostedAccessibility {
    let wake_window = Arc::clone(window);
    HostedAccessibility::new(
        window.as_ref(),
        Arc::new(move || wake_window.request_redraw()),
        interactive,
        window.scale_factor() as f32,
    )
}

#[cfg(not(target_os = "android"))]
pub(super) fn forward_accessibility_window_event(
    accessibility: &mut HostedAccessibility,
    window: &dyn winit::window::Window,
    event: &winit::event::WindowEvent,
) {
    #[cfg(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    ))]
    match event {
        winit::event::WindowEvent::Moved(outer_position) => {
            let (outer_origin, outer_size, inner_origin, inner_size) =
                unix_root_window_bounds(window, *outer_position, window.surface_size());
            accessibility.set_root_window_bounds(
                outer_origin,
                outer_size,
                inner_origin,
                inner_size,
            );
        }
        winit::event::WindowEvent::SurfaceResized(inner_size) => {
            let outer_position = window.outer_position().unwrap_or_default();
            let (outer_origin, outer_size, inner_origin, inner_size) =
                unix_root_window_bounds(window, outer_position, *inner_size);
            accessibility.set_root_window_bounds(
                outer_origin,
                outer_size,
                inner_origin,
                inner_size,
            );
        }
        winit::event::WindowEvent::Focused(is_focused) => {
            accessibility.update_window_focus_state(*is_focused);
        }
        _ => {}
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    )))]
    {
        let _ = (accessibility, window, event);
    }
}

/// A point or a size on the root window, as AccessKit takes them.
#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
type RootPair = (f64, f64);

/// The outer origin and size, then the inner ones.
#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
fn unix_root_window_bounds(
    window: &dyn winit::window::Window,
    outer_position: winit::dpi::PhysicalPosition<i32>,
    inner_size: winit::dpi::PhysicalSize<u32>,
) -> (RootPair, RootPair, RootPair, RootPair) {
    let surface_position = window.surface_position();
    let inner_position = winit::dpi::PhysicalPosition::new(
        outer_position.x + surface_position.x,
        outer_position.y + surface_position.y,
    );
    let outer_origin: (f64, f64) = outer_position.cast::<f64>().into();
    let outer_size: (f64, f64) = window.outer_size().cast::<f64>().into();
    let inner_origin: (f64, f64) = inner_position.cast::<f64>().into();
    let inner_size: (f64, f64) = inner_size.cast::<f64>().into();
    (outer_origin, outer_size, inner_origin, inner_size)
}
