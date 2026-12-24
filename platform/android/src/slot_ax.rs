//! AccessKit tree publication for the window document.
//!
//! [`accesskit_android::InjectingAdapter`] injects an accessibility delegate
//! into the Activity's decor view through an embedded dex, so screen readers
//! walk the same Runtime tree as desktop hosts via [`AccessTreeProjector`].
//! The adapter publishes name/role/value and queues reader actions; the host
//! drains them through [`MobileRuntime::apply_accessibility_action`]. Click /
//! Focus / SetValue / SetSelection activate Button, Switch, and TextInput.
//! Scroll and virtual-list coverage is a later phase.

use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use accesskit::{ActionHandler, ActionRequest, ActivationHandler, TreeUpdate};
use accesskit_android::InjectingAdapter;
use accesskit_android::jni;
use accesskit_android::jni::objects::JObject;
use android_activity::{AndroidApp, AndroidAppWaker};
use nana_ui_accesskit::AccessTreeProjector;

use nana_mobile_host::MobileRuntime;

struct InitialTree {
    activated: Arc<AtomicBool>,
    needs_initial_sync: Arc<AtomicBool>,
    waker: AndroidAppWaker,
}

impl ActivationHandler for InitialTree {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.activated.store(true, Ordering::Release);
        self.needs_initial_sync.store(true, Ordering::Release);
        self.waker.wake();
        None
    }
}

/// Reader actions are queued by the platform adapter and drained by the host
/// before the next accessibility publication.
#[derive(Clone, Default)]
struct SlotActions {
    pending: Arc<Mutex<Vec<ActionRequest>>>,
}

impl ActionHandler for SlotActions {
    fn do_action(&mut self, request: ActionRequest) {
        if let Ok(mut pending) = self.pending.lock() {
            pending.push(request);
        }
    }
}

/// Owns the Android accessibility delegate for the control slot.
pub struct SlotAccessibility {
    adapter: InjectingAdapter,
    projector: AccessTreeProjector,
    actions: SlotActions,
    activated: Arc<AtomicBool>,
    needs_initial_sync: Arc<AtomicBool>,
}

impl SlotAccessibility {
    /// Attach the accessibility delegate to the Activity's decor view with
    /// lazy activation gating so inactive frames pay zero tree projection cost.
    pub fn new(app: &AndroidApp, runtime: &mut MobileRuntime) -> Result<Self, String> {
        runtime.set_accessibility_enabled(false);
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) }
            .map_err(|error| format!("a11y jvm: {error}"))?;
        let mut env = vm
            .attach_current_thread()
            .map_err(|error| format!("a11y attach: {error}"))?;
        // `activity_as_ptr` is a global ref; never drop it as a local ref.
        let activity = ManuallyDrop::new(unsafe {
            JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject)
        });
        let window = env
            .call_method(&*activity, "getWindow", "()Landroid/view/Window;", &[])
            .and_then(|value| value.l())
            .map_err(|error| format!("a11y window: {error}"))?;
        let decor = env
            .call_method(&window, "getDecorView", "()Landroid/view/View;", &[])
            .and_then(|value| value.l())
            .map_err(|error| format!("a11y decor view: {error}"))?;

        let projector = AccessTreeProjector::new_empty(true, runtime.viewport().scale);
        let actions = SlotActions::default();
        let activated = Arc::new(AtomicBool::new(false));
        let needs_initial_sync = Arc::new(AtomicBool::new(false));
        let initial_tree = InitialTree {
            activated: Arc::clone(&activated),
            needs_initial_sync: Arc::clone(&needs_initial_sync),
            waker: app.create_waker(),
        };
        let adapter = InjectingAdapter::new(&mut env, &decor, initial_tree, actions.clone());
        Ok(Self {
            adapter,
            projector,
            actions,
            activated,
            needs_initial_sync,
        })
    }

    pub fn is_activated(&self) -> bool {
        self.activated.load(Ordering::Acquire)
    }

    pub fn needs_initial_sync(&self) -> bool {
        self.needs_initial_sync.load(Ordering::Acquire)
    }

    /// Publish pending accessibility updates. Early-returns with zero tree
    /// projection while TalkBack has not activated the tree.
    pub fn push(&mut self, runtime: &mut MobileRuntime) {
        if !self.is_activated() {
            return;
        }
        let scale = runtime.viewport().scale;
        if self.needs_initial_sync.swap(false, Ordering::AcqRel) {
            runtime.set_accessibility_enabled(true);
            let _ = runtime.take_accessibility_updates();
            let snapshot = runtime.accessibility_snapshot();
            let update = self
                .projector
                .synchronize(snapshot, scale)
                .unwrap_or_else(|| self.projector.full_update());
            self.adapter.update_if_active(|| update);
            return;
        }
        for update in runtime.take_accessibility_updates() {
            if let Some(tree_update) = self.projector.synchronize(update, scale) {
                self.adapter.update_if_active(|| tree_update);
            }
        }
    }

    /// Drain TalkBack actions and apply them through the Runtime's typed
    /// accessibility contract. Invalid or unsupported requests are ignored.
    /// Returns whether anything was drained (the host then repaints).
    pub fn drain_actions(&mut self, runtime: &mut MobileRuntime) -> bool {
        let pending = self
            .actions
            .pending
            .lock()
            .map(|mut actions| std::mem::take(&mut *actions))
            .unwrap_or_default();
        let drained = !pending.is_empty();
        for request in pending {
            let Some(request) = self.projector.project_action(request) else {
                continue;
            };
            let _ = runtime.apply_accessibility_action(request);
        }
        drained
    }
}
