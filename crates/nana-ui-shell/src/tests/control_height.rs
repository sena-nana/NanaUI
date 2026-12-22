use crate::SettingsCollapsibleCard;
use nana_ui_runtime::icons::Icons;
use nana_ui_runtime::{AppContext, DocumentId};

#[test]
fn an_installed_control_height_reaches_a_sidebar_row() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let row = context
        .create_component(document, crate::SidebarRow::new("舞台"))
        .unwrap();
    let height_of = |context: &AppContext| {
        context.world().extract_nodes(&[row.stable_id()])[0]
            .source_style
            .layout
            .height
    };
    let px = nana_ui_core::LengthSpec::Px;
    // Sidebar rows default to Small; Medium is `control_height`.
    assert_eq!(
        height_of(&context),
        Some(px(nana_ui_core::UI_METRICS.compact_control_height))
    );
    let mut metrics = nana_ui_core::UI_METRICS;
    metrics.compact_control_height = 36.0;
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
    assert_eq!(height_of(&context), Some(px(36.0)));
}

#[test]
fn an_installed_compact_height_reaches_a_sidebar_footer_button() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let button = context
        .create_component(
            document,
            crate::SidebarFooterButton::new("设置", Icons::Settings),
        )
        .unwrap();
    let extent_of = |context: &AppContext| {
        let layout = &context.world().extract_nodes(&[button.stable_id()])[0]
            .source_style
            .layout;
        (
            layout.width,
            layout.height,
            layout.min_width,
            layout.min_height,
        )
    };
    let install = |context: &mut AppContext, compact: f32| {
        let mut metrics = nana_ui_core::UI_METRICS;
        metrics.compact_control_height = compact;
        context
            .set_style_tokens(
                nana_ui_core::ThemeAppearance::Dark,
                metrics,
                nana_ui_core::SemanticPalette::dark(),
                nana_ui_core::SemanticPalette::dark().surface,
            )
            .unwrap()
    };
    let px = nana_ui_core::LengthSpec::Px;
    let default = nana_ui_core::UI_METRICS.compact_control_height;
    assert_eq!(
        extent_of(&context),
        (
            Some(px(default)),
            Some(px(default)),
            Some(px(default)),
            Some(px(default))
        )
    );
    assert!(install(&mut context, 36.0));
    assert_eq!(
        extent_of(&context),
        (
            Some(px(36.0)),
            Some(px(36.0)),
            Some(px(36.0)),
            Some(px(36.0))
        )
    );
    // A spent `width: 28` would survive this shrink and the square would not.
    assert!(install(&mut context, 20.0));
    assert_eq!(
        extent_of(&context),
        (
            Some(px(20.0)),
            Some(px(20.0)),
            Some(px(20.0)),
            Some(px(20.0))
        )
    );
}

#[test]
fn an_installed_compact_height_reaches_a_settings_disclosure() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let summary = context
        .create_component(document, nana_ui_runtime::Text::new("高级"))
        .unwrap();
    let details = context
        .create_component(document, nana_ui_runtime::Text::new("明细"))
        .unwrap();
    let card = context
        .create_component(
            document,
            crate::SettingsCollapsibleCard::new(false)
                .summary(summary.stable_id())
                .details(details.stable_id()),
        )
        .unwrap();
    assert!(SettingsCollapsibleCard::assemble(&mut context, card).unwrap());
    let disclosure = context
        .read(card, |card| card.disclosure)
        .unwrap()
        .expect("disclosure");
    let extent_of = |context: &AppContext| {
        let layout = &context.world().extract_nodes(&[disclosure])[0]
            .source_style
            .layout;
        (
            layout.width,
            layout.height,
            layout.min_width,
            layout.min_height,
        )
    };
    let install = |context: &mut AppContext, compact: f32| {
        let mut metrics = nana_ui_core::UI_METRICS;
        metrics.compact_control_height = compact;
        context
            .set_style_tokens(
                nana_ui_core::ThemeAppearance::Dark,
                metrics,
                nana_ui_core::SemanticPalette::dark(),
                nana_ui_core::SemanticPalette::dark().surface,
            )
            .unwrap()
    };
    let px = nana_ui_core::LengthSpec::Px;
    let default = nana_ui_core::UI_METRICS.compact_control_height;
    assert_eq!(
        extent_of(&context),
        (
            Some(px(default)),
            Some(px(default)),
            Some(px(default)),
            Some(px(default))
        )
    );
    assert!(install(&mut context, 36.0));
    assert_eq!(
        extent_of(&context),
        (
            Some(px(36.0)),
            Some(px(36.0)),
            Some(px(36.0)),
            Some(px(36.0))
        )
    );
    assert!(install(&mut context, 20.0));
    assert_eq!(
        extent_of(&context),
        (
            Some(px(20.0)),
            Some(px(20.0)),
            Some(px(20.0)),
            Some(px(20.0))
        )
    );
}
