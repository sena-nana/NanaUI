//! Where a paint output says its floating surfaces are painted, written
//! with nothing but the facade's names: a reader that depends on `nana-ui`
//! alone asks the output, and has the names of the slots a component
//! paints them in without their numbers.

use nana_ui::runtime::LayoutBox;
use nana_ui::runtime::scene_contract::{
    EDITOR_COMPLETION_PANEL_SLOT, EDITOR_HOVER_PANEL_SLOT, EDITOR_SIGNATURE_PANEL_SLOT,
    SELECT_MENU_SURFACE_SLOT, WidgetFloatingOverlay, WidgetFloatingOverlayKind, WidgetPaintOp,
    WidgetPaintOutput, WidgetQuad, WidgetTaggedOp,
};

fn rect(x: f32) -> LayoutBox {
    LayoutBox {
        x,
        y: 4.0,
        width: 120.0,
        height: 60.0,
    }
}

fn painted(kind: WidgetFloatingOverlayKind, slots: &[u64]) -> WidgetPaintOutput {
    WidgetPaintOutput {
        ops: slots
            .iter()
            .map(|&slot| {
                WidgetTaggedOp::new(
                    slot,
                    WidgetPaintOp::Quad(WidgetQuad {
                        rect: rect(slot as f32),
                        ..WidgetQuad::default()
                    }),
                )
            })
            .collect(),
        floating_overlay: Some(WidgetFloatingOverlay {
            kind,
            overlay_mount: Default::default(),
            trigger_content: None,
        }),
        ..WidgetPaintOutput::default()
    }
}

#[test]
fn a_paint_output_hands_over_where_its_overlay_is_painted_by_name() {
    let menu = painted(
        WidgetFloatingOverlayKind::AttachedPopup,
        &[SELECT_MENU_SURFACE_SLOT],
    );
    let surface: Option<LayoutBox> = menu.attached_popup_surface();
    assert_eq!(surface, Some(rect(SELECT_MENU_SURFACE_SLOT as f32)));
    assert_eq!(menu.editor_popup_panels(), None);

    let editor = painted(
        WidgetFloatingOverlayKind::EditorPopup,
        &[EDITOR_COMPLETION_PANEL_SLOT, EDITOR_SIGNATURE_PANEL_SLOT],
    );
    let panels: Option<[Option<LayoutBox>; 3]> = editor.editor_popup_panels();
    assert_eq!(
        panels,
        Some([
            Some(rect(EDITOR_COMPLETION_PANEL_SLOT as f32)),
            None,
            Some(rect(EDITOR_SIGNATURE_PANEL_SLOT as f32)),
        ])
    );
    assert_eq!(editor.attached_popup_surface(), None);

    // A panel painted in the hover popup's slot is the second one.
    let hover = painted(
        WidgetFloatingOverlayKind::EditorPopup,
        &[EDITOR_HOVER_PANEL_SLOT],
    );
    assert_eq!(
        hover.editor_popup_panels(),
        Some([None, Some(rect(EDITOR_HOVER_PANEL_SLOT as f32)), None])
    );
}
