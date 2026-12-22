//! A widget that paints its own surface keeps its theme roles off its whole
//! box, and a state's colour reaches the paint it is meant for.
use nana_ui::runtime::*;
use nana_ui_core::SemanticColorRole;
use nana_ui_scene::{ScenePrimitiveKind, UiScene};

fn laid_out(cx: &mut AppContext, document: DocumentId) -> UiScene {
    let work = cx.take_system_work();
    cx.resolve_styles(&work.style).unwrap();
    cx.layout_document(document, LayoutViewport::new(800.0, 600.0))
        .unwrap();
    let mut scene = UiScene::new();
    scene.apply_delta(cx.world().extract_document(document), []);
    scene
}

fn role(cx: &AppContext, role: SemanticColorRole) -> [f32; 4] {
    cx.world().style_model().color(role).as_rgba_array()
}

#[test]
fn a_progress_track_role_is_not_laid_over_the_whole_row() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(941).unwrap();
    let progress = cx
        .create_component(document, Progress::new(0.4, 1.0))
        .unwrap()
        .stable_id();
    let scene = laid_out(&mut cx, document);
    let quads: Vec<u64> = scene
        .primitives()
        .filter(|p| p.node == progress && matches!(p.kind, ScenePrimitiveKind::Quad { .. }))
        .map(|p| p.id.slot)
        .collect();
    assert!(!quads.is_empty(), "the track and fill are painted");
    assert!(!quads.contains(&0), "no square root surface: {quads:?}");
}

#[test]
fn an_invalid_range_draws_its_thumb_edge_in_danger() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(942).unwrap();
    let field = cx
        .create_component(
            document,
            RangeField::new(0.5, 0.0, 1.0, 0.1)
                .label("Gain")
                .invalid(true),
        )
        .unwrap()
        .stable_id();
    let danger = role(&cx, SemanticColorRole::Danger);
    let scene = laid_out(&mut cx, document);
    assert!(
        scene.primitives().any(|p| p.node == field
            && matches!(&p.kind, ScenePrimitiveKind::Quad { border_color: Some(edge), border_width, .. }
                if *border_width > 0.0 && edge.to_srgb() == danger)),
        "the thumb's edge says the value is invalid"
    );
}

#[test]
fn a_busy_confirm_quiets_the_cancel_action() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(943).unwrap();
    let mut confirm = ConfirmDialog::new("Delete", "Cannot be undone");
    confirm.busy = true;
    let dialog = cx.create_component(document, confirm).unwrap();
    let cancel = cx
        .create_detached_component(document, Button::new("Cancel"))
        .unwrap()
        .stable_id();
    let commit = cx
        .create_detached_component(document, Button::new("Delete"))
        .unwrap()
        .stable_id();
    cx.set_confirm_slots(
        dialog,
        ConfirmSlots {
            title_icon: None,
            body: None,
            footer: None,
            close_action: None,
            cancel,
            secondary: None,
            confirm: commit,
        },
    )
    .unwrap();
    let muted = role(&cx, SemanticColorRole::Muted);
    let scene = laid_out(&mut cx, document);
    let label = scene
        .primitives()
        .find_map(|p| match &p.kind {
            ScenePrimitiveKind::Text { color, .. } if p.node == cancel => Some(*color),
            _ => None,
        })
        .expect("the cancel label is painted");
    assert_eq!(label.map(|color| color.to_srgb()), Some(muted));
}
