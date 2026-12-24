//! Theme intent survives compiled CSS cascade, responsive rules and live installs.
use nana_ui_core::{ThemeAppearance, ThemeDefinition};
use nana_ui_runtime::view::{signal, theme_signal};
use nana_ui_runtime::{AppContext, DocumentId, LayoutViewport, view};
use std::cell::Cell;

fn frames(cx: &mut AppContext, document: DocumentId) {
    cx.begin_frame_profile();
    for _ in 0..6 {
        let work = cx.take_system_work();
        cx.resolve_styles(&work.style).unwrap();
        cx.layout_document(document, LayoutViewport::new(800.0, 600.0))
            .unwrap();
    }
    cx.finish_frame_profile();
}

#[test]
fn compiled_theme_values_follow_live_installs_and_literal_overrides() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let flag = Cell::new(None);
    let observer = Cell::new(None);
    let mounted = cx.mount_view_root(document, || {
        let literal = signal(false);
        flag.set(Some(literal));
        observer.set(Some(theme_signal()));
        view! {
            <style>
                .panel { width: 400px; padding: theme(space-md); gap: theme(space-xs); }
                .copy { font-size: theme(type-body); font-weight: theme(weight-semibold); line-height: theme(line-tall); height: calc(2 * theme(line-tall) + theme(space-xs)); }
                .copy.literal { font-size: 13px; height: 40px; }
            </style>
            <Column class="panel">
                <Text class="copy" class:literal={literal}>"Theme values"</Text>
            </Column>
        }
    }).unwrap();
    let root = mounted.roots()[0];
    let text = cx.world().node(root).unwrap().children[0];
    frames(&mut cx, document);
    assert_eq!(cx.world().layout_box(text).unwrap().height, 40.0);
    let mut changed = ThemeDefinition::NANA_DARK;
    changed.typography.body = 19.0;
    changed.typography.line_tall = 24.0;
    changed.typography.semibold = 650;
    changed.tokens.spacing.md = 20.0;
    changed.tokens.spacing.xs = 6.0;
    cx.set_theme_definition(&changed).unwrap();
    frames(&mut cx, document);
    let style = cx.world().computed_style(text).unwrap();
    assert_eq!(style.font_size, 19.0);
    assert_eq!(style.font_weight, Some(650));
    assert_eq!(cx.world().layout_box(text).unwrap().height, 54.0);
    assert_eq!(cx.world().layout_box(text).unwrap().x, 20.0);
    assert_eq!(observer.get().unwrap().get().typography().body, 19.0);
    let mut palette_only = changed.clone();
    palette_only.tokens.palette = nana_ui_core::SemanticPalette::light();
    cx.take_system_work();
    cx.set_theme_definition(&palette_only).unwrap();
    let work = cx.take_system_work();
    assert!(
        work.layout_frontier_seeds.is_empty(),
        "palette changes do not lay out token-bound nodes"
    );
    assert!(
        work.text.is_empty(),
        "palette changes do not mark text dirty before style resolution"
    );
    assert!(
        !work.style.contains(&text),
        "palette changes only mark nodes carrying palette dependencies"
    );
    cx.resolve_styles(&work.style).unwrap();
    let after = cx.take_system_work();
    let theme_work = cx.last_theme_work_counters();
    assert!(
        after.text.is_empty() && theme_work.text_nodes_from_style == 0,
        "palette changes do not reshape token-bound text"
    );
    assert!(
        after.layout_frontier_seeds.is_empty() && theme_work.layout_nodes_from_style == 0,
        "palette changes do not lay out token-bound nodes"
    );
    flag.get().unwrap().set(true);
    frames(&mut cx, document);
    assert_eq!(cx.world().computed_style(text).unwrap().font_size, 13.0);
    assert_eq!(cx.world().layout_box(text).unwrap().height, 40.0);
    flag.get().unwrap().set(false);
    frames(&mut cx, document);
    assert_eq!(cx.world().computed_style(text).unwrap().font_size, 19.0);
}

#[test]
fn responsive_token_and_literal_variants_keep_their_cascade_on_theme_switch() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let flag = Cell::new(None);
    let mounted = cx.mount_view_root(document, || {
        let narrow = signal(false);
        flag.set(Some(narrow));
        view! {
            <style>
                .host { container-type: inline-size; width: 400px; }
                .host.narrow { width: 200px; }
                .item { height: theme(space-page); padding-left: theme(space-md); }
                @container (max-width: 300px) { .item { height: 30px; padding-left: theme(space-xl); } }
            </style>
            <Column class="host" class:narrow={narrow}>
                <Column class="item" />
            </Column>
        }
    }).unwrap();
    let item = cx.world().node(mounted.roots()[0]).unwrap().children[0];
    frames(&mut cx, document);
    assert_eq!(cx.world().layout_box(item).unwrap().height, 24.0);
    flag.get().unwrap().set(true);
    frames(&mut cx, document);
    assert_eq!(cx.world().layout_box(item).unwrap().height, 30.0);
    let mut theme = ThemeDefinition::NANA_DARK;
    theme.tokens.spacing.page = 36.0;
    theme.tokens.spacing.xl = 18.0;
    cx.set_theme_definition(&theme).unwrap();
    frames(&mut cx, document);
    assert_eq!(cx.world().layout_box(item).unwrap().height, 30.0);
    flag.get().unwrap().set(false);
    frames(&mut cx, document);
    assert_eq!(cx.world().layout_box(item).unwrap().height, 36.0);
    cx.set_preset_theme(ThemeAppearance::Light).unwrap();
    frames(&mut cx, document);
    assert_eq!(cx.world().layout_box(item).unwrap().height, 24.0);
}

#[test]
fn a_duration_badge_exports_its_new_intrinsic_width_after_a_theme_install() {
    use nana_ui_core::{LengthSpec, TypeRole};
    use nana_ui_runtime::{Stack, Text, Thumbnail};
    let mut cx = AppContext::new();
    let document = DocumentId::new(991).unwrap();
    let root = cx
        .create_component(
            document,
            Stack::column(0.0).with_layout(|layout| {
                layout.width = Some(LengthSpec::Px(400.0));
                layout.height = Some(LengthSpec::Px(200.0));
            }),
        )
        .unwrap();
    let badge = cx
        .create_detached_component(document, Thumbnail::badge())
        .unwrap();
    let text = cx
        .create_detached_component(
            document,
            Text::new("23:10").typography(TypeRole::Meta).truncating(),
        )
        .unwrap();
    cx.append_child(root, badge).unwrap();
    cx.append_child(badge, text).unwrap();
    let settle = |cx: &mut AppContext| {
        for _ in 0..6 {
            let work = cx.take_system_work();
            cx.resolve_styles(&work.style).unwrap();
            cx.shape_text(&work.text, &mut nana_ui_runtime::MeasureTextShaper)
                .unwrap();
            cx.layout_document(document, LayoutViewport::new(800.0, 600.0))
                .unwrap();
            cx.shape_text_for_layout(document, &mut nana_ui_runtime::MeasureTextShaper)
                .unwrap();
        }
    };
    settle(&mut cx);
    let width = cx.world().layout_box(badge.stable_id()).unwrap().width;
    let mut theme = ThemeDefinition::NANA_DARK;
    theme.typography.meta = 30.0;
    theme.typography.line = 40.0;
    cx.set_theme_definition(&theme).unwrap();
    let scheduled = cx.take_system_work();
    assert!(
        scheduled.text.contains(&text.stable_id()),
        "new typography must reshape before layout"
    );
    cx.restore_system_work(scheduled);
    settle(&mut cx);
    let text_width = cx.world().text_metrics(text.stable_id()).unwrap().width;
    let badge_box = cx.world().layout_box(badge.stable_id()).unwrap();
    let text_box = cx.world().layout_box(text.stable_id()).unwrap();
    assert_eq!(
        cx.world()
            .computed_style(text.stable_id())
            .unwrap()
            .font_size,
        30.0
    );
    assert!(
        badge_box.width > width * 1.5,
        "badge must grow from {width} to fit {text_width}, actual {badge_box:?}"
    );
    assert!(
        text_box.height >= 29.5,
        "text height must be remeasured: {text_box:?}"
    );
    assert!(
        text_box.width + 0.5 >= text_width,
        "duration must fit, {text_box:?} vs {text_width}"
    );
}

#[test]
fn all_emitted_style_ops_compile_and_execute_against_runtime_patch() {
    nana_ui_view_macros::__test_all_style_ops!();
    let mut emitted = nana_ui_runtime::LayoutStyle::default();
    let count = __apply_all_style_ops(&mut emitted);
    assert_eq!(count, nana_ui_core::STYLE_OP_COUNT);

    let mut direct = nana_ui_runtime::LayoutStyle::default();
    for op in nana_ui_core::sample_style_ops() {
        op.apply(&mut direct);
    }
    // `MaterialRef::new` assigns a fresh atomic instance id per construction;
    // verify each material's program/parameters/textures match, then compare all
    // remaining fields for exact equality.
    for (e, d) in [
        (
            emitted.paint.background_material.as_ref(),
            direct.paint.background_material.as_ref(),
        ),
        (
            emitted.paint.border_material.as_ref(),
            direct.paint.border_material.as_ref(),
        ),
        (
            emitted.paint.text_material.as_ref(),
            direct.paint.text_material.as_ref(),
        ),
    ] {
        let (e, d) = (e.expect("emitted material"), d.expect("direct material"));
        assert_eq!(e.program().source, d.program().source);
        assert_eq!(e.parameters(), d.parameters());
        assert_eq!(e.textures(), d.textures());
    }
    emitted.paint.background_material = None;
    emitted.paint.border_material = None;
    emitted.paint.text_material = None;
    direct.paint.background_material = None;
    direct.paint.border_material = None;
    direct.paint.text_material = None;
    assert_eq!(emitted, direct);
}
