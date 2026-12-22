use crate::Toast;
use nana_ui_core::ToastTone;
use nana_ui_runtime::{
    ActionMenu, AppContext, Button, DocumentId, MutationQueue, OverlayHost, OverlayKey,
};
use std::sync::Arc;

#[test]
fn an_installed_compact_height_reaches_a_dismissible_toast() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let toast = context
        .create_component(
            document,
            crate::Toast::new("Copied", nana_ui_core::ToastTone::Info).dismissible(true),
        )
        .unwrap();
    // The dismiss target is a part the toast's height is measured from
    // (#205); the style names no height of its own.
    let height_of = |context: &mut AppContext| {
        for _ in 0..2 {
            let work = context.take_system_work();
            context.resolve_styles(&work.style).unwrap();
            context
                .shape_text(&work.text, &mut nana_ui_runtime::MeasureTextShaper)
                .unwrap();
            context
                .layout_document(document, nana_ui_runtime::LayoutViewport::new(400.0, 300.0))
                .unwrap();
        }
        assert_eq!(
            context
                .world()
                .node_style(toast.stable_id())
                .unwrap()
                .layout
                .min_height,
            None
        );
        context
            .world()
            .layout_box(toast.stable_id())
            .unwrap()
            .height
    };
    let padding = nana_ui_core::ToastRecipe::DEFAULT.padding;
    let block = padding.top + padding.bottom;
    let default = block + nana_ui_core::UI_METRICS.compact_control_height;
    assert_eq!(height_of(&mut context), default);
    let mut metrics = nana_ui_core::UI_METRICS;
    metrics.compact_control_height = 40.0;
    assert!(
        context
            .set_style_tokens(
                nana_ui_core::ThemeAppearance::Dark,
                metrics,
                nana_ui_core::SemanticPalette::dark(),
                nana_ui_core::SemanticPalette::dark().surface,
            )
            .unwrap()
    );
    assert_eq!(height_of(&mut context), block + 40.0);
}

/// A composite makes a component it holds a live region; the component
/// projecting its own accessibility state again keeps the setting.
#[test]
fn a_live_region_survives_its_component_projecting_its_own_state() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let toast = context
        .create_component(
            document,
            crate::Toast::new("Saved", nana_ui_core::ToastTone::Success),
        )
        .unwrap();
    let mut live = MutationQueue::new();
    live.set_live(
        toast.stable_id(),
        Some(nana_ui_runtime::AccessibilityLive::Polite),
    );
    context.commit_mutations(live).unwrap();
    context
        .update_component(toast, |toast, _| toast.title = Arc::from("Exported"))
        .unwrap();
    let projected = context
        .world()
        .project_accessibility_nodes(&[toast.stable_id()])
        .pop()
        .expect("projected");
    assert_eq!(projected.label.as_deref(), Some("Exported"));
    assert_eq!(
        projected.live,
        Some(nana_ui_runtime::AccessibilityLive::Polite)
    );
}

#[test]
/// A toast never owns focus: it must not move focus when it shows or hides,
/// and a control hidden while it shows cannot keep it from hiding again.
fn a_toast_leaves_focus_alone_and_still_hides_after_its_origin_disappears() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let origin = context
        .create_component(document, Button::new("Import"))
        .unwrap();
    let other = context
        .create_component(document, Button::new("Other"))
        .unwrap();
    let host = context
        .create_component(document, OverlayHost::new())
        .unwrap();
    let toast = context
        .create_component(document, Toast::new("Working", ToastTone::Info))
        .unwrap();
    context.append_child(host, toast).unwrap();
    context.focus_node(document, origin.stable_id()).unwrap();
    assert!(context.activate_overlay(host, toast).unwrap());
    assert_eq!(context.world().focused(document), Some(origin.stable_id()));

    context
        .update_component(origin, |button, _cx| {
            Arc::make_mut(&mut button.style.layout).hidden = true;
        })
        .unwrap();
    context.focus_node(document, other.stable_id()).unwrap();

    assert!(context.dismiss_overlay(host).unwrap());
    assert_eq!(
        context
            .world()
            .overlay_host(host.stable_id())
            .unwrap()
            .active,
        None
    );
    assert_eq!(context.world().focused(document), Some(other.stable_id()));

    assert!(context.activate_overlay(host, toast).unwrap());
    assert!(context.dismiss_overlay(host).unwrap());
    assert_eq!(context.world().focused(document), Some(other.stable_id()));
}

#[test]
/// A host fills its whole region, so it may only take the pointer while a
/// modal overlay is up. A toast has to leave the workspace usable.
fn only_a_modal_overlay_makes_the_host_take_the_pointer() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let host = context
        .create_component(document, OverlayHost::new())
        .unwrap();
    let toast = context
        .create_component(document, Toast::new("Save failed", ToastTone::Danger))
        .unwrap();
    let menu = context
        .create_component(document, ActionMenu::new().open(true))
        .unwrap();
    context.append_child(host, toast).unwrap();
    context.append_child(host, menu).unwrap();

    let pointer_events = |context: &AppContext| {
        context
            .world()
            .interaction(host.stable_id())
            .unwrap()
            .pointer_events
    };

    assert!(!pointer_events(&context));
    assert!(context.activate_overlay(host, toast).unwrap());
    assert!(!pointer_events(&context));
    assert!(context.activate_overlay(host, menu).unwrap());
    assert!(pointer_events(&context));
    assert!(context.dismiss_overlay(host).unwrap());
    assert!(!pointer_events(&context));
}

#[test]
/// Escape belongs to whatever the toast floats over, not to the toast.
fn a_toast_does_not_swallow_escape() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let host = context
        .create_component(document, OverlayHost::new())
        .unwrap();
    let toast = context
        .create_component(document, Toast::new("Save failed", ToastTone::Danger))
        .unwrap();
    context.append_child(host, toast).unwrap();
    context.activate_overlay(host, toast).unwrap();

    assert!(
        !context
            .route_overlay_key(document, OverlayKey::Escape)
            .unwrap()
    );
    assert_eq!(
        context
            .world()
            .overlay_host(host.stable_id())
            .unwrap()
            .active,
        Some(toast.stable_id())
    );
}
