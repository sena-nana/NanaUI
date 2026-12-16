//! Declarative [`DragOverlayView`] with viewport-fixed positioning and enter/exit
//! [`Transition`]s.

use std::sync::{Arc, Mutex};

use nana_ui_core::{LengthSpec, MotionRole, MotionTokens, PointerEventsSpec, PositionSpec};

use super::controls::StyledComponent;
use super::node::{AnyView, IntoView, ViewBuilder, widget};
use super::prop::{FieldWrite, IntoProp, PropSource};
use super::structural::when;
use super::transition::Transition;
use crate::{DragOverlay, Stack, TOP_LAYER_Z_INDEX};

/// Declarative floating drag-overlay view builder positioned at `origin` in
/// viewport coordinates while `active` is true, with [`Transition`] enter/exit
/// animations.
pub struct DragOverlayView {
    active: PropSource<bool>,
    origin: PropSource<(f32, f32)>,
    content: Arc<dyn Fn() -> AnyView + Send + Sync + 'static>,
    transition: Option<Transition>,
    z_index: i32,
}

/// Builds a declarative [`DragOverlayView`] bound to `active` and `origin`.
pub fn drag_overlay_view<V: IntoView + 'static>(
    active: impl IntoProp<bool>,
    origin: impl IntoProp<(f32, f32)>,
    content: impl Fn() -> V + Send + Sync + 'static,
) -> DragOverlayView {
    DragOverlayView {
        active: active.into_source(),
        origin: origin.into_source(),
        content: Arc::new(move || content().into_any()),
        transition: None,
        z_index: TOP_LAYER_Z_INDEX,
    }
}

/// Convenience builder binding a [`DragOverlayView`] directly to a [`DragOverlay`]
/// reactive prop/signal.
pub fn drag_overlay<V: IntoView + 'static>(
    overlay: impl IntoProp<DragOverlay>,
    content: impl Fn() -> V + Send + Sync + 'static,
) -> DragOverlayView {
    let shared = Arc::new(Mutex::new(overlay.into_source()));
    let active_src = Arc::clone(&shared);
    let origin_src = Arc::clone(&shared);
    drag_overlay_view(
        move || active_src.lock().unwrap().get().active,
        move || origin_src.lock().unwrap().get().resolved_origin,
        content,
    )
}

impl DragOverlayView {
    /// Custom enter/exit [`Transition`] (defaults to [`MotionRole::OverlayFade`]).
    pub fn transition(mut self, transition: Transition) -> Self {
        self.transition = Some(transition);
        self
    }

    /// Z-index for the overlay wrapper (defaults to [`TOP_LAYER_Z_INDEX`]).
    pub fn z_index(mut self, z_index: i32) -> Self {
        self.z_index = z_index;
        self
    }
}

struct DragOverlayOrigin;

impl FieldWrite<Stack, (f32, f32)> for DragOverlayOrigin {
    const FIELD: &'static str = "DragOverlayView.origin";

    fn write(target: &mut Stack, (x, y): (f32, f32)) {
        let layout = Arc::make_mut(&mut target.node_style_mut().layout);
        layout.position = PositionSpec::Fixed;
        layout.offset_left = Some(LengthSpec::Px(x));
        layout.offset_top = Some(LengthSpec::Px(y));
        layout.pointer_events = Some(PointerEventsSpec::None);
    }

    fn differs(target: &Stack, &(x, y): &(f32, f32)) -> bool {
        let layout = &target.node_style().layout;
        layout.position != PositionSpec::Fixed
            || layout.offset_left != Some(LengthSpec::Px(x))
            || layout.offset_top != Some(LengthSpec::Px(y))
    }
}

impl IntoView for DragOverlayView {
    fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
        let active = self.active;
        let origin = Arc::new(Mutex::new(self.origin));
        let content = self.content;
        let z_index = self.z_index;
        let transition = self.transition.unwrap_or_else(|| {
            Transition::fade(MotionTokens::DEFAULT.duration(MotionRole::OverlayFade))
        });
        when(
            move || active.get(),
            move || {
                let origin_src = Arc::clone(&origin);
                widget(Stack::column(f32::default()).with_layout(move |l| {
                    l.position = PositionSpec::Fixed;
                    l.z_index = Some(z_index);
                    l.pointer_events = Some(PointerEventsSpec::None);
                }))
                .prop::<(f32, f32), DragOverlayOrigin>(move || origin_src.lock().unwrap().get())
                .children((content)())
            },
        )
        .transition(transition)
        .build(vb);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{signal, text};
    use crate::{AppContext, DocumentId};

    #[test]
    fn drag_overlay_view_positions_and_transitions_on_active_toggle() {
        let doc = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let state = signal(DragOverlay::default());

        let view = cx
            .mount_view_root(doc, move || {
                drag_overlay(state, || text("拖拽预览")).into_any()
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(view.roots().len(), 1);
        let host_id = view.roots()[0];
        assert!(cx.world().node(host_id).unwrap().children.is_empty());

        let mut next = DragOverlay::default();
        next.begin(
            None,
            crate::DragSourcePresentation::Lifted,
            (120.0, 80.0),
            (40.0, 20.0),
            (800.0, 600.0),
        );
        state.set(next);
        cx.flush_reactive().unwrap();

        let children = &cx.world().node(host_id).unwrap().children;
        assert_eq!(children.len(), 1);
        let root_id = children[0];
        let style = cx.world().node_style(root_id).unwrap();
        assert_eq!(style.layout.position, PositionSpec::Fixed);
        assert_eq!(style.layout.offset_left, Some(LengthSpec::Px(100.0)));
        assert_eq!(style.layout.offset_top, Some(LengthSpec::Px(70.0)));
    }
}
