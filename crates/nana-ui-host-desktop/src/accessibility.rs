#![cfg(not(target_os = "android"))]

use std::collections::VecDeque;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use accesskit::{ActionHandler, ActionRequest, ActivationHandler, TreeUpdate};
#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
use accesskit::{DeactivationHandler, Rect};
use nana_ui_accesskit::AccessibilityProjector;
use nana_ui_runtime::AccessibilityUpdate;
use raw_window_handle::HasWindowHandle;

#[derive(Clone)]
struct CurrentTree {
    projector: Arc<Mutex<AccessibilityProjector>>,
    activated: Arc<AtomicBool>,
    request_redraw: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl ActivationHandler for CurrentTree {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.activated.store(true, Ordering::Release);
        if let Some(request_redraw) = &self.request_redraw {
            request_redraw();
        }
        Some(self.projector.lock().ok()?.full_update())
    }
}

impl CurrentTree {
    fn unpublished(
        interactive: bool,
        scale_factor: f32,
        request_redraw: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        Self {
            projector: Arc::new(Mutex::new(AccessibilityProjector::new_empty(
                interactive,
                scale_factor,
                true,
            ))),
            activated: Arc::new(AtomicBool::new(false)),
            request_redraw,
        }
    }

    #[cfg(test)]
    fn from_projector(projector: Arc<Mutex<AccessibilityProjector>>) -> Self {
        Self {
            projector,
            activated: Arc::new(AtomicBool::new(false)),
            request_redraw: None,
        }
    }

    fn synchronize(&self, update: AccessibilityUpdate, scale_factor: f32) -> Option<TreeUpdate> {
        let mut projector = self.projector.lock().expect("accessibility projector");
        projector.synchronize_update(update, scale_factor)
    }
}

struct QueuedActions {
    requests: Arc<Mutex<VecDeque<ActionRequest>>>,
    has_pending: Arc<AtomicBool>,
    request_redraw: Arc<dyn Fn() + Send + Sync>,
}

const MAX_PENDING_ACCESSIBILITY_ACTIONS: usize = 256;

fn enqueue_accessibility_action(
    requests: &mut VecDeque<ActionRequest>,
    request: ActionRequest,
) -> bool {
    if requests.len() >= MAX_PENDING_ACCESSIBILITY_ACTIONS {
        return false;
    }
    requests.push_back(request);
    true
}

impl ActionHandler for QueuedActions {
    fn do_action(&mut self, request: ActionRequest) {
        if let Ok(mut requests) = self.requests.lock()
            && enqueue_accessibility_action(&mut requests, request)
        {
            self.has_pending.store(true, Ordering::Release);
            (self.request_redraw)();
        }
    }
}

#[cfg(target_os = "windows")]
fn native_adapter<W: HasWindowHandle + ?Sized>(
    window: &W,
    activation: CurrentTree,
    action: QueuedActions,
) -> accesskit_windows::SubclassingAdapter {
    use raw_window_handle::RawWindowHandle;

    let handle = window
        .window_handle()
        .expect("AccessKit requires a live window handle");
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        panic!("hosted AccessKit on Windows requires an HWND");
    };
    accesskit_windows::SubclassingAdapter::new(
        accesskit_windows::HWND(handle.hwnd.get() as *mut _),
        activation,
        action,
    )
}

#[cfg(target_os = "macos")]
fn native_adapter<W: HasWindowHandle + ?Sized>(
    window: &W,
    activation: CurrentTree,
    action: QueuedActions,
) -> accesskit_macos::SubclassingAdapter {
    use raw_window_handle::RawWindowHandle;

    let handle = window
        .window_handle()
        .expect("AccessKit requires a live window handle");
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        panic!("hosted AccessKit on macOS requires an NSView");
    };
    unsafe { accesskit_macos::SubclassingAdapter::new(handle.ns_view.as_ptr(), activation, action) }
}

#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
struct UnixDeactivation {
    activated: Arc<AtomicBool>,
}

#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
impl DeactivationHandler for UnixDeactivation {
    fn deactivate_accessibility(&mut self) {
        self.activated.store(false, Ordering::Release);
    }
}

/// AT-SPI attaches over D-Bus; there is no HWND/NSView-style window handle.
#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
fn native_adapter<W: HasWindowHandle + ?Sized>(
    _window: &W,
    activation: CurrentTree,
    action: QueuedActions,
) -> accesskit_unix::Adapter {
    let deactivation = UnixDeactivation {
        activated: Arc::clone(&activation.activated),
    };
    accesskit_unix::Adapter::new(activation, action, deactivation)
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "android",
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
)))]
fn native_adapter<W: HasWindowHandle + ?Sized>(
    _window: &W,
    _activation: CurrentTree,
    _action: QueuedActions,
) -> Option<()> {
    None
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn raise_accesskit_update<A>(adapter: &mut A, update: TreeUpdate)
where
    A: AccessKitUpdate,
{
    if let Some(events) = adapter.update_if_active(|| update) {
        events.raise();
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
fn raise_accesskit_update(adapter: &mut accesskit_unix::Adapter, update: TreeUpdate) {
    adapter.update_if_active(|| update);
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "android",
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
)))]
fn raise_accesskit_update(_adapter: &mut Option<()>, _update: TreeUpdate) {}

#[cfg(any(target_os = "windows", target_os = "macos"))]
trait AccessKitUpdate {
    type Events: RaiseEvents;

    fn update_if_active(
        &mut self,
        update_factory: impl FnOnce() -> TreeUpdate,
    ) -> Option<Self::Events>;
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
trait RaiseEvents {
    fn raise(self);
}

#[cfg(target_os = "windows")]
impl AccessKitUpdate for accesskit_windows::SubclassingAdapter {
    type Events = accesskit_windows::QueuedEvents;

    fn update_if_active(
        &mut self,
        update_factory: impl FnOnce() -> TreeUpdate,
    ) -> Option<Self::Events> {
        accesskit_windows::SubclassingAdapter::update_if_active(self, update_factory)
    }
}

#[cfg(target_os = "windows")]
impl RaiseEvents for accesskit_windows::QueuedEvents {
    fn raise(self) {
        accesskit_windows::QueuedEvents::raise(self);
    }
}

#[cfg(target_os = "macos")]
impl AccessKitUpdate for accesskit_macos::SubclassingAdapter {
    type Events = accesskit_macos::QueuedEvents;

    fn update_if_active(
        &mut self,
        update_factory: impl FnOnce() -> TreeUpdate,
    ) -> Option<Self::Events> {
        accesskit_macos::SubclassingAdapter::update_if_active(self, update_factory)
    }
}

#[cfg(target_os = "macos")]
impl RaiseEvents for accesskit_macos::QueuedEvents {
    fn raise(self) {
        accesskit_macos::QueuedEvents::raise(self);
    }
}

/// Per-window native adapter. Only actions with a backend-neutral hosted path
/// (currently `Click` / `Focus`) trigger mutations; `SetValue` and scroll
/// offsets wait for a matching runtime command.
pub(crate) struct HostedAccessibility {
    #[cfg(target_os = "windows")]
    adapter: accesskit_windows::SubclassingAdapter,
    #[cfg(target_os = "macos")]
    adapter: accesskit_macos::SubclassingAdapter,
    #[cfg(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    ))]
    adapter: accesskit_unix::Adapter,
    #[cfg(not(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "android",
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    )))]
    adapter: Option<()>,
    current_tree: CurrentTree,
    requests: Arc<Mutex<VecDeque<ActionRequest>>>,
    has_pending_actions: Arc<AtomicBool>,
}

impl HostedAccessibility {
    pub(crate) fn new<W: HasWindowHandle + ?Sized>(
        window: &W,
        request_redraw: Arc<dyn Fn() + Send + Sync>,
        interactive: bool,
        scale_factor: f32,
    ) -> Self {
        // A native window must keep its own exposed root when focus moves into
        // a child. Generic Runtime roots are otherwise filtered by AccessKit,
        // and mounting/replacing documents must not replace the HWND provider.
        // A prepared document is not necessarily a presented document. Keep
        // activation limited to the native root until the first publication.
        let current_tree =
            CurrentTree::unpublished(interactive, scale_factor, Some(Arc::clone(&request_redraw)));
        let requests = Arc::new(Mutex::new(VecDeque::new()));
        let has_pending_actions = Arc::new(AtomicBool::new(false));
        let actions = QueuedActions {
            requests: Arc::clone(&requests),
            has_pending: Arc::clone(&has_pending_actions),
            request_redraw,
        };
        let adapter = native_adapter(window, current_tree.clone(), actions);
        Self {
            adapter,
            current_tree,
            requests,
            has_pending_actions,
        }
    }

    pub(crate) fn is_activated(&self) -> bool {
        self.current_tree.activated.load(Ordering::Acquire)
    }

    pub(crate) fn sync_state(&self, scale_factor: f32) -> (bool, Option<u64>) {
        let projector = self
            .current_tree
            .projector
            .lock()
            .expect("accessibility projector");
        let scale_factor_changed =
            (projector.scale_factor() - scale_factor.max(0.01)).abs() > f32::EPSILON;
        (scale_factor_changed, projector.generation())
    }

    #[cfg_attr(
        not(any(
            target_os = "linux",
            target_os = "dragonfly",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd"
        )),
        allow(dead_code)
    )]
    pub(crate) fn set_root_window_bounds(
        &mut self,
        outer_origin: (f64, f64),
        outer_size: (f64, f64),
        inner_origin: (f64, f64),
        inner_size: (f64, f64),
    ) {
        #[cfg(any(
            target_os = "linux",
            target_os = "dragonfly",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd"
        ))]
        {
            self.adapter.set_root_window_bounds(
                Rect::from_origin_size(outer_origin, outer_size),
                Rect::from_origin_size(inner_origin, inner_size),
            );
        }
        #[cfg(not(any(
            target_os = "linux",
            target_os = "dragonfly",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd"
        )))]
        {
            let _ = (outer_origin, outer_size, inner_origin, inner_size);
        }
    }

    #[cfg_attr(
        not(any(
            target_os = "linux",
            target_os = "dragonfly",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd"
        )),
        allow(dead_code)
    )]
    pub(crate) fn update_window_focus_state(&mut self, is_focused: bool) {
        #[cfg(any(
            target_os = "linux",
            target_os = "dragonfly",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd"
        ))]
        self.adapter.update_window_focus_state(is_focused);
        #[cfg(not(any(
            target_os = "linux",
            target_os = "dragonfly",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd"
        )))]
        {
            let _ = is_focused;
        }
    }

    pub(crate) fn synchronize(&mut self, update: AccessibilityUpdate, scale_factor: f32) {
        // Drop the projector lock before entering native UIA/AccessKit code:
        // raising events can synchronously request a fresh activation tree.
        if let Some(update) = self.current_tree.synchronize(update, scale_factor) {
            raise_accesskit_update(&mut self.adapter, update);
        }
    }

    pub(crate) fn take_actions(&self) -> Vec<nana_ui_runtime::AccessibilityActionRequest> {
        if !self.has_pending_actions.load(Ordering::Acquire) {
            return Vec::new();
        }
        let requests = {
            let Ok(mut requests) = self.requests.lock() else {
                return Vec::new();
            };
            self.has_pending_actions.store(false, Ordering::Release);
            std::mem::take(&mut *requests)
        };
        if requests.is_empty() {
            return Vec::new();
        }
        let projector = self
            .current_tree
            .projector
            .lock()
            .expect("accessibility projector");
        requests
            .into_iter()
            .filter_map(|request| projector.project_action_request(request))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use accesskit::{Action, NodeId, Role, TreeId};
    use nana_ui_accesskit::FOREST_ROOT_ID;
    use nana_ui_runtime::{
        AccessibilityDelta, AccessibilityNode, AccessibilityRole, LayoutBox, StableNodeId,
    };

    fn node(id: u64, parent: Option<u64>, children: &[u64]) -> AccessibilityNode {
        AccessibilityNode {
            id: StableNodeId::new(id).unwrap(),
            parent: parent.and_then(StableNodeId::new),
            children: children
                .iter()
                .copied()
                .filter_map(StableNodeId::new)
                .collect(),
            role: AccessibilityRole::Generic,
            secure: false,
            label: None,
            description: None,
            role_description: None,
            value: None,
            disabled: false,
            display_only: false,
            inert: false,
            checked: None,
            mixed: false,
            orientation: None,
            selected: None,
            level: None,
            expanded: None,
            active_descendant: None,
            position_in_set: None,
            set_size: None,
            multiselectable: false,
            has_popup: false,
            multiline: false,
            editable: false,
            selection: None,
            modal: false,
            busy: false,
            invalid: false,
            live: None,
            numeric_minimum: None,
            numeric_maximum: None,
            numeric_step: None,
            numeric_value: None,
            scroll_x: None,
            scroll_y: None,
            focused: false,
            bounds: LayoutBox::default(),
            transform: None,
            scroll: [0.0, 0.0],
            clip: None,
            writing: Default::default(),
        }
    }

    #[test]
    fn unpublished_window_exposes_only_its_root_until_the_first_publication() {
        let mut current = CurrentTree::unpublished(true, 1.0, None);
        assert!(!current.activated.load(Ordering::Acquire));
        let initial = current.request_initial_tree().unwrap();
        assert!(current.activated.load(Ordering::Acquire));
        assert_eq!(initial.nodes.len(), 1);
        assert_eq!(initial.nodes[0].0, FOREST_ROOT_ID);
        assert_eq!(initial.nodes[0].1.role(), Role::Window);
        assert!(initial.nodes[0].1.children().is_empty());
        assert_eq!(initial.focus, FOREST_ROOT_ID);
        assert_eq!(current.projector.lock().unwrap().generation(), None);

        let mut control = node(2, Some(1), &[]);
        control.role = AccessibilityRole::Button;
        control.label = Some("Published button".into());
        current
            .synchronize(
                AccessibilityUpdate::Full {
                    generation: Some(7),
                    nodes: vec![node(1, None, &[2]), control],
                },
                1.0,
            )
            .unwrap();
        let published = current.request_initial_tree().unwrap();
        assert_eq!(published.nodes.len(), 3);
        assert_eq!(published.tree.unwrap().root, FOREST_ROOT_ID);
        assert!(
            published
                .nodes
                .iter()
                .any(|(id, value)| *id == NodeId(2) && value.label() == Some("Published button"))
        );
        assert_eq!(current.projector.lock().unwrap().generation(), Some(7));
    }

    #[test]
    fn native_activation_materializes_current_state_only_when_requested() {
        let children = (2..=10_001).collect::<Vec<_>>();
        let mut nodes = vec![node(1, None, &children)];
        nodes.extend(children.iter().map(|id| node(*id, Some(1), &[])));
        let mut editor = nodes[1].clone();
        editor.role = AccessibilityRole::TextInput;
        editor.editable = true;
        editor.value = Some("Before".into());
        nodes[1] = editor.clone();
        let current = CurrentTree::from_projector(Arc::new(Mutex::new(
            AccessibilityProjector::retain(nodes, true, 1.0, Some(0), true),
        )));
        let mut activation = current.clone();
        for generation in 1..=4 {
            editor.value = Some(format!("Edited {generation}").into());
            editor.focused = true;
            let update = current
                .synchronize(
                    AccessibilityUpdate::Delta(AccessibilityDelta {
                        generation,
                        updated: vec![editor.clone()],
                        removed: vec![],
                    }),
                    1.0,
                )
                .unwrap();
            assert_eq!(update.focus, NodeId(2));
            assert_eq!(update.nodes.len(), 2); // Editor and its text run.
            assert!(update.tree.is_none());
            assert!(current.projector.try_lock().is_ok()); // Native callbacks may reenter now.
        }
        let before = activation.request_initial_tree().unwrap();
        assert_eq!(before.tree.as_ref().unwrap().root, FOREST_ROOT_ID);
        assert_eq!(
            before
                .nodes
                .iter()
                .find(|(id, _)| *id == NodeId(2))
                .unwrap()
                .1
                .value(),
            Some("Edited 4")
        );
        current
            .synchronize(
                AccessibilityUpdate::Delta(AccessibilityDelta {
                    generation: 5,
                    updated: vec![],
                    removed: vec![StableNodeId::new(2).unwrap()],
                }),
                1.0,
            )
            .unwrap();
        let after = activation.request_initial_tree().unwrap();
        assert_eq!(after.focus, FOREST_ROOT_ID);
        assert!(after.nodes.iter().all(|(id, _)| *id != NodeId(2)));
        assert!(before.nodes.iter().any(|(id, _)| *id == NodeId(2)));
        assert_eq!(after.nodes.len(), 10_001); // Runtime nodes plus the window, no orphan text run.
    }

    #[test]
    fn activation_always_returns_the_latest_complete_tree() {
        let (initial, _) = AccessibilityProjector::new(vec![node(1, None, &[])], false, 1.0);
        let current = Arc::new(Mutex::new(initial));
        let mut activation = CurrentTree::from_projector(Arc::clone(&current));

        assert_eq!(
            activation
                .request_initial_tree()
                .unwrap()
                .tree
                .unwrap()
                .root,
            NodeId(1)
        );
        assert_eq!(
            activation
                .request_initial_tree()
                .unwrap()
                .tree
                .unwrap()
                .root,
            NodeId(1)
        );

        let (replacement, _) = AccessibilityProjector::new(vec![node(9, None, &[])], false, 1.0);
        *current.lock().unwrap() = replacement;
        assert_eq!(
            activation
                .request_initial_tree()
                .unwrap()
                .tree
                .unwrap()
                .root,
            NodeId(9)
        );
    }

    #[test]
    fn action_queue_is_bounded_and_preserves_accepted_fifo_order() {
        let mut requests = VecDeque::new();
        for index in 0..=MAX_PENDING_ACCESSIBILITY_ACTIONS {
            let accepted = enqueue_accessibility_action(
                &mut requests,
                ActionRequest {
                    action: Action::Click,
                    target_tree: TreeId::ROOT,
                    target_node: NodeId(index as u64 + 1),
                    data: None,
                },
            );
            assert_eq!(accepted, index < MAX_PENDING_ACCESSIBILITY_ACTIONS);
        }
        assert_eq!(requests.len(), MAX_PENDING_ACCESSIBILITY_ACTIONS);
        assert_eq!(requests.front().unwrap().target_node, NodeId(1));
        assert_eq!(
            requests.back().unwrap().target_node,
            NodeId(MAX_PENDING_ACCESSIBILITY_ACTIONS as u64)
        );
    }
}
