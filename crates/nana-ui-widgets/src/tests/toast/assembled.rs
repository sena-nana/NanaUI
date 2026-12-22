use crate::Toast;
use nana_ui_core::{
    FlexDirection, LengthSpec, ThemeAppearance, ThemeDefinition, ToastGlyphs, ToastIndicator,
    ToastRecipe,
};
use nana_ui_runtime::__framework::{assert_matches_cold, bundled_face_shaper, product_frame};
use nana_ui_runtime::icons::Icons;
use nana_ui_runtime::{
    AppContext, Button, DocumentId, Entity, LayoutPartKind, LayoutViewport, StableNodeId, Stack,
};

fn viewport() -> LayoutViewport {
    LayoutViewport::new(700.0, 600.0)
}

/// Spacing and a toast recipe moved: the paddings the components default
/// to, the gaps their parts read, and a toast's insets, mark and gap.
fn moved_theme() -> ThemeDefinition {
    let mut theme = ThemeDefinition::for_appearance(ThemeAppearance::Light);
    theme.tokens.spacing.xxs += 1.0;
    theme.tokens.spacing.xs += 1.0;
    theme.tokens.spacing.sm += 2.0;
    theme.tokens.spacing.md += 3.0;
    theme.tokens.spacing.xxxl += 4.0;
    theme.tokens.spacing.page += 3.0;
    theme.tokens.spacing.page_tight += 2.0;
    theme.bump().with_toast(ToastRecipe {
        indicator: ToastIndicator::Dot { size: 9.0 },
        padding: nana_ui_core::DialogInsets::new(14.0, 6.0, 20.0),
        gap: 5.0,
        ..ToastRecipe::DEFAULT
    })
}

/// A toast mark taller than the copy, and one with no mark at all.
fn toast_theme(indicator: ToastIndicator) -> ThemeDefinition {
    ThemeDefinition::NANA_DARK.with_toast(ToastRecipe {
        indicator,
        ..ToastRecipe::DEFAULT
    })
}

fn tall_mark() -> ToastIndicator {
    ToastIndicator::Glyph {
        size: 40.0,
        glyphs: ToastGlyphs {
            info: Icons::About,
            success: Icons::ShieldCheck,
            warning: Icons::Eye,
            danger: Icons::Close,
        },
    }
}

/// Padding an author writes on the box.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Padding {
    Default,
    /// The edge the parts are laid out from.
    Lead(f32),
    /// The other edges.
    Rest(f32),
    /// The `padding` shorthand alone, on every edge.
    Uniform(f32),
}

impl Padding {
    fn apply(self, layout: &mut nana_ui_core::LayoutStyle, axis: FlexDirection) {
        match (self, axis) {
            (Self::Default, _) => {}
            (Self::Lead(px), FlexDirection::Column) => {
                layout.padding_top = Some(LengthSpec::Px(px))
            }
            (Self::Lead(px), FlexDirection::Row) => layout.padding_left = Some(LengthSpec::Px(px)),
            (Self::Rest(px), _) => {
                layout.padding_left = Some(LengthSpec::Px(px));
                layout.padding_right = Some(LengthSpec::Px(px));
                layout.padding_bottom = Some(LengthSpec::Px(px));
            }
            (Self::Uniform(px), _) => layout.padding = Some(LengthSpec::Px(px)),
        }
    }
}

/// Where layout put `id`'s padding, parts and first child, against what it
/// declares: the content box is the padding box inset by the declared
/// padding (the parts' room is not padding), the band at its start is
/// `extent` long, and the first child starts past it.
fn assert_laid_out_before_children(
    cx: &AppContext,
    id: StableNodeId,
    padding: Padding,
    first_part: Option<LayoutPartKind>,
    child: Option<StableNodeId>,
    extent: f32,
    axis: FlexDirection,
) {
    let world = cx.world();
    let result = world.layout_result(id).unwrap();
    let declared = world.node_style(id).unwrap().layout.resolved_padding();
    let (padding_box, content) = (result.padding_box, result.content_box);
    let used = (content.x - padding_box.x, content.y - padding_box.y);
    assert!((used.0 - declared.left).abs() < 1e-3, "{id:?}: {used:?}");
    assert!((used.1 - declared.top).abs() < 1e-3, "{id:?}: {used:?}");
    if let Padding::Lead(px) = padding {
        let used = match axis {
            FlexDirection::Column => used.1,
            FlexDirection::Row => used.0,
        };
        assert!((used - px).abs() < 1e-3, "{id:?}: {used} for {px}");
    }
    if let Padding::Uniform(px) = padding {
        let used = [
            content.y - padding_box.y,
            padding_box.x + padding_box.width - content.x - content.width,
            padding_box.y + padding_box.height - content.y - content.height,
            content.x - padding_box.x,
        ];
        assert!(
            used.iter().all(|edge| (edge - px).abs() < 1e-3),
            "{id:?}: {used:?} for {px}"
        );
    }
    let lead = nana_ui_runtime::__framework::world_leading_parts(world, id).unwrap_or_default();
    assert_eq!(lead.extent, extent, "{id:?}");
    let start = |bounds: nana_ui_runtime::LayoutBox| match axis {
        FlexDirection::Column => (bounds.y, content.y),
        FlexDirection::Row => (bounds.x, content.x),
    };
    if let Some(kind) = first_part {
        let part = result
            .parts
            .iter()
            .find(|part| part.kind == kind)
            .unwrap_or_else(|| panic!("{kind:?} of {id:?}"))
            .bounds;
        let (at, from) = start(part);
        assert!(
            (at - from).abs() < 1e-3,
            "{kind:?} of {id:?}: {at} from {from}"
        );
    }
    if let Some(child) = child {
        let (at, from) = start(world.layout_box(child).unwrap());
        assert!(
            (at - from - extent).abs() < 1e-3,
            "child of {id:?}: {at} from {from} + {extent}"
        );
    }
}

fn toast_view(description: bool) -> crate::Toast {
    let mut view = crate::Toast::new("Export complete", nana_ui_core::ToastTone::Success);
    if description {
        view = view.description("Master sent to disk");
    }
    view
}

/// An assembled toast in a 420px column above a button, under `theme`
/// when given, laid out once.
fn toast_page(
    description: bool,
    theme: Option<&ThemeDefinition>,
) -> (AppContext, Entity<crate::Toast>) {
    let document = DocumentId::new(1).unwrap();
    let mut cx = crate::tests::context();
    if let Some(theme) = theme {
        cx.set_theme_definition(theme).unwrap();
    }
    let root = cx
        .create_component(document, Stack::column(4.0).width(LengthSpec::Px(420.0)))
        .unwrap();
    let toast = cx
        .create_detached_component(document, toast_view(description))
        .unwrap();
    cx.append_child(root, toast).unwrap();
    Toast::assemble(&mut cx, toast).unwrap();
    let below = cx
        .create_detached_component(document, Button::new("Below"))
        .unwrap();
    cx.append_child(root, below).unwrap();
    product_frame(&mut cx, document, viewport(), &mut bundled_face_shaper());
    (cx, toast)
}

/// An assembled toast through recipes that move its insets, its gap and its
/// mark, a mark taller than its copy and no mark at all, each reached by a
/// theme switch on its own, then with its description coming and going: its
/// padding is the recipe's alone, the mark starts where it ends and the copy
/// past the mark and its gap, the content box is at least as tall as the
/// mark, and each step lays out what a cold layout does.
#[test]
fn issue385_assembled_toast_mark_lays_out_before_its_copy_like_a_cold_layout() {
    let document = DocumentId::new(1).unwrap();
    let mut shaper = bundled_face_shaper();
    let (mut cx, toast) = toast_page(false, None);
    let themes = [
        moved_theme(),
        toast_theme(tall_mark()),
        toast_theme(ToastIndicator::None),
        toast_theme(ToastIndicator::Dot { size: 8.0 }),
        toast_theme(ToastIndicator::Dot { size: 30.0 }),
    ];
    let mut description = false;
    for theme in &themes {
        // Consecutive recipes differ in what the parts read alone, so the
        // switch is the only thing that can move them.
        for switch in [true, false, false] {
            if switch {
                cx.set_theme_definition(theme).unwrap();
            } else {
                description = !description;
                cx.update_component(toast, |view, _| {
                    view.description = toast_view(description).description;
                })
                .unwrap();
            }
            product_frame(&mut cx, document, viewport(), &mut shaper);
            let (mut cold, cold_toast) = toast_page(description, Some(theme));
            assert_eq!(cold_toast.stable_id(), toast.stable_id());
            assert_matches_cold(&mut cx, &mut cold, document);
            let id = toast.stable_id();
            let world = cx.world();
            let recipe = *world.theme().recipes().toast();
            let mark = recipe.indicator.size();
            let lead = if matches!(recipe.indicator, ToastIndicator::None) {
                0.0
            } else {
                mark + recipe.gap
            };
            let result = world.layout_result(id).unwrap();
            let copy = world.node(id).unwrap().children[0];
            assert_laid_out_before_children(
                &cx,
                id,
                Padding::Lead(recipe.padding.inline),
                (mark > 0.0).then_some(LayoutPartKind::LeadingContent),
                Some(copy),
                lead,
                FlexDirection::Row,
            );
            assert!(result.content_box.height >= mark - 1e-3, "{result:?}");
        }
    }
}
