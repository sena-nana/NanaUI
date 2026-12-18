//! The opacity an isolation group presents, wherever it is evaluated.
//!
//! Before its compositor layer is promoted a group's fade is sampled on the
//! CPU and written into [`OpacityGroup::opacity`]. Once promoted, the group
//! names a GPU motion track instead: the painter's shader evaluates that
//! track at the scene's motion clock and keeps `opacity` only as what to
//! show while the track applies nothing. A test that asks how far a fade has
//! come has to ask the same way.

use nana_ui::RuntimeDocument;
use nana_ui_core::motion::{AnimatableProperty, MotionHandle, MotionValue, pack_gpu_property};
use nana_ui_scene::OpacityGroup;

/// What `group` composites its content at in the frame `runtime` last
/// flushed: its own opacity, or the value of the track it names, evaluated
/// as the painter's shader does.
pub fn presented_opacity(runtime: &RuntimeDocument, group: &OpacityGroup) -> f32 {
    let Some(index) = group.opacity_motion_id.checked_sub(1) else {
        return group.opacity;
    };
    let scene = runtime.scene();
    let packed = scene
        .motion_gpu_descriptors()
        .get(index as usize)
        .unwrap_or_else(|| panic!("{:?} names track {index}, which is not packed", group.node));
    assert!(
        packed.is_live(),
        "{:?} names track {index}, which has ended",
        group.node
    );
    assert_eq!(
        packed.property,
        pack_gpu_property(AnimatableProperty::Opacity),
        "{:?} fades by a track of another property",
        group.node
    );
    let sample = runtime
        .context()
        .world()
        .motion_descriptors()
        .evaluate(
            MotionHandle::from_parts(index, packed.generation),
            scene.motion_gpu_now(),
        )
        .unwrap_or_else(|| panic!("{:?}: the packed track is not the store's", group.node));
    match sample.value {
        MotionValue::Scalar(value) if sample.applies => value.clamp(0.0, 1.0),
        _ => group.opacity,
    }
}
