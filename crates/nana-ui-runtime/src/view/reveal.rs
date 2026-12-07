//! Hover- and focus-within reveal helpers that preserve Tab order and
//! layout geometry while fading resting opacity between `0.0` and `1.0`.

use std::sync::Arc;

use super::controls::StyledComponent;
use super::node::El;
use super::prop::FieldWrite;
use super::reactive::{Signal, signal};
use crate::{ComponentView, FocusWithinChanged, PointerHoverChanged};

/// Tracks whether a container subtree currently has pointer hover or keyboard
/// focus so trailing action strips can stay in Tab order at `opacity: 0.0`
/// while resting.
#[derive(Clone, Copy)]
pub struct RevealState {
    hovered: Signal<bool>,
    focused: Signal<bool>,
}

impl Default for RevealState {
    fn default() -> Self {
        Self::new()
    }
}

impl RevealState {
    pub fn new() -> Self {
        Self {
            hovered: signal(false),
            focused: signal(false),
        }
    }

    pub fn shown(self) -> bool {
        self.hovered.get() || self.focused.get()
    }

    /// Attach [`PointerHoverChanged`] and [`FocusWithinChanged`] listeners on `container`.
    pub fn listen<C: ComponentView, K>(self, container: El<C, K>) -> El<C, K> {
        container
            .on(move |event: &PointerHoverChanged| {
                self.hovered.set_if_changed(event.hovered);
            })
            .on(move |event: &FocusWithinChanged| {
                self.focused.set_if_changed(event.focused);
            })
    }

    /// Bind `target`'s opacity (`1.0` when `always_visible()` or `self.shown()`,
    /// `0.0` otherwise) without removing it from layout or keyboard Tab order.
    pub fn bind_opacity<C, K>(
        self,
        target: El<C, K>,
        always_visible: impl Fn() -> bool + Send + Sync + 'static,
    ) -> El<C, K>
    where
        C: ComponentView + StyledComponent,
    {
        target.prop::<f32, RevealOpacity>(move || {
            if always_visible() || self.shown() {
                1.0
            } else {
                0.0
            }
        })
    }
}

/// Bind `target`'s opacity to `state` (revealed on hover or focus within `container`).
pub fn reveal_within<C, K>(
    state: RevealState,
    target: El<C, K>,
    always_visible: impl Fn() -> bool + Send + Sync + 'static,
) -> El<C, K>
where
    C: ComponentView + StyledComponent,
{
    state.bind_opacity(target, always_visible)
}

struct RevealOpacity;

impl<C: StyledComponent> FieldWrite<C, f32> for RevealOpacity {
    const FIELD: &'static str = "style.layout.opacity";

    fn write(target: &mut C, opacity: f32) {
        let style = target.node_style_mut();
        let next = (opacity < 1.0).then_some(opacity);
        if style.layout.opacity != next {
            Arc::make_mut(&mut style.layout).opacity = next;
        }
    }

    fn differs(target: &C, opacity: &f32) -> bool {
        let next = (*opacity < 1.0).then_some(*opacity);
        target.node_style().layout.opacity != next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::controls::{row, text};
    use crate::view::node_ref;
    use crate::{AppContext, DocumentId};

    #[test]
    fn reveal_state_tracks_hover_and_focus_within_to_toggle_opacity() {
        let mut cx = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        let root_ref = node_ref();
        let target_ref = node_ref();
        cx.mount_view_root(doc, {
            let root_ref = root_ref.clone();
            let target_ref = target_ref.clone();
            move || {
                let reveal = RevealState::new();
                let trail = reveal_within(
                    reveal,
                    row().children(text("act")).node_ref(target_ref.clone()),
                    || false,
                );
                reveal
                    .listen(row().children(trail))
                    .node_ref(root_ref.clone())
            }
        })
        .unwrap();

        let root = root_ref.get_untracked().expect("root mounted");
        let trail = target_ref.get_untracked().expect("target mounted");
        assert_eq!(
            cx.world().node_style(trail).unwrap().layout.opacity,
            Some(0.0)
        );

        let root_entity = crate::Entity::<crate::Stack>::from_stable_id(root);
        cx.update_component(root_entity, |_, vcx| {
            vcx.emit(PointerHoverChanged { hovered: true });
        })
        .unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(cx.world().node_style(trail).unwrap().layout.opacity, None);

        cx.update_component(root_entity, |_, vcx| {
            vcx.emit(PointerHoverChanged { hovered: false });
            vcx.emit(FocusWithinChanged { focused: true });
        })
        .unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(cx.world().node_style(trail).unwrap().layout.opacity, None);

        cx.update_component(root_entity, |_, vcx| {
            vcx.emit(FocusWithinChanged { focused: false });
        })
        .unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(
            cx.world().node_style(trail).unwrap().layout.opacity,
            Some(0.0)
        );
    }
}
