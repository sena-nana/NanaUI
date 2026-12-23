//! Theme tokens and recipes reach the shell's own surfaces.

use std::sync::Arc;
use std::time::Duration;

use nana_ui_core::{
    Easing, ElevationRole, LengthSpec, Menu, MenuBar, MenuEntry, MenuRecipe, MotionPatch,
    SpacingStep, ThemeAppearance, ThemePatch, builtin_theme_arc,
};
use nana_ui_runtime::__framework::cx_assembled_slot;
use nana_ui_runtime::__framework::test_input::{Gesture, KeyFixture, TestInput};
use nana_ui_runtime::{
    AppContext, DocumentId, InputModifiers, LayoutViewport, MeasureTextShaper, NodeStyle, Stack,
    component_animation_id, component_animation_kinds,
};

use crate::app_menu_bar::MenuBarParts;
use crate::{AppMenuBar, SidebarSection};

fn layout(context: &mut AppContext, document: DocumentId) {
    let work = context.take_system_work();
    context.resolve_styles(&work.style).unwrap();
    context
        .shape_text(&work.text, &mut MeasureTextShaper)
        .unwrap();
    context
        .layout_document(document, LayoutViewport::new(800.0, 600.0))
        .unwrap();
    let follow_up = context.take_system_work();
    context.resolve_styles(&follow_up.style).unwrap();
}

#[test]
fn live_motion_tokens_drive_the_sidebar_section_animation() {
    let mut context = crate::tests::context();
    let doc = DocumentId::new(1).unwrap();

    let base = builtin_theme_arc(ThemeAppearance::Dark);
    let custom_motion = Arc::new(
        ThemePatch::default()
            .with_motion_patch(MotionPatch {
                sidebar_collapse_ms: Some(400),
                expand_easing: Some(Easing::Linear),
                ..Default::default()
            })
            .apply_to_compiled(&base)
            .unwrap(),
    );
    context.set_theme_tokens(custom_motion).unwrap();

    let section = context
        .create_component(
            doc,
            SidebarSection::new("Files")
                .collapsible(true)
                .expanded(true),
        )
        .unwrap();
    layout(&mut context, doc);

    // The toggle uses overridden `sidebar_collapse_ms` (400ms > 260ms default) and `Linear`.
    assert!(SidebarSection::activate(&mut context, section).unwrap());
    let sidebar_anim =
        component_animation_id(component_animation_kinds::SIDEBAR, section.stable_id())
            .expect("sidebar animation id");
    assert!(context.world().animation_is_active(sidebar_anim));

    let _ = context.advance_animations(Duration::from_millis(270));
    assert!(
        context.world().animation_is_active(sidebar_anim),
        "400ms sidebar animation must still run after default 260ms elapsed"
    );
    let linear_progress = context.read(section, |s| s.animation_progress).unwrap();
    assert!(
        (linear_progress - (1.0 - 270.0 / 400.0)).abs() < 0.02,
        "expected linear collapse progress near 0.325, got {linear_progress}"
    );
    let _ = context.advance_animations(Duration::from_millis(410));
    assert!(!context.world().animation_is_active(sidebar_anim));
}

#[test]
fn menu_recipe_overrides_reach_the_menu_bar() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let recipe = MenuRecipe {
        bar_elevation: ElevationRole::Surface,
        mark_width: 24.0,
        bar_title_padding_x: SpacingStep::Xl,
        ..MenuRecipe::DEFAULT
    };
    let scope = context
        .create_component(
            document,
            Stack::column(0.0).style(NodeStyle {
                theme_patch: Some(Arc::new(ThemePatch::default().with_recipe(recipe))),
                ..NodeStyle::default()
            }),
        )
        .unwrap();
    let bar = AppMenuBar::new(MenuBar::new([Menu::new(
        "File",
        [MenuEntry::item(1, "New").checked(true)],
    )]));
    let menu_bar = context.create_component(document, bar).unwrap();
    context.append_child(scope, menu_bar).unwrap();
    layout(&mut context, document);

    assert!(AppMenuBar::toggle_keyboard(&mut context, menu_bar).unwrap());
    let down = Gesture::from(KeyFixture {
        pressed: true,
        key: "ArrowDown".into(),
        text: None,
        code: "ArrowDown".into(),
        repeat: false,
        modifiers: InputModifiers::default(),
    });
    assert!(
        TestInput::default()
            .dispatch(&mut context, document, &down)
            .unwrap()
            .prevent_default
    );
    layout(&mut context, document);

    let parts = cx_assembled_slot::<MenuBarParts>(&context, menu_bar.stable_id())
        .cloned()
        .unwrap();
    let world = context.world();
    let title_style = &world.node_style(parts.titles[0].0).unwrap().layout;
    assert_eq!(
        title_style.padding_left,
        Some(LengthSpec::Px(
            world.theme().spacing().resolve(SpacingStep::Xl)
        ))
    );
    let panel_style = &world.node_style(parts.panels[0].panel).unwrap().layout;
    let bar_shadow = world.theme().effects().shadow(ElevationRole::Surface);
    assert_eq!(panel_style.paint.box_shadows.len(), 1);
    assert_eq!(
        panel_style.paint.box_shadows[0].blur_radius,
        bar_shadow.blur_radius
    );
    let mark_id = parts.panels[0].rows[0].texts.unwrap()[0];
    assert_eq!(
        world.node_style(mark_id).unwrap().layout.width,
        Some(LengthSpec::Px(24.0))
    );
}
