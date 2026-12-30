//! A list row's note and a select option's hint reach the scene as their own
//! text, beside the label they go with, and a row's icon lines up with that
//! label's box.

use nana_ui::RuntimeDocument;
use nana_ui_core::{AlignSpec, ControlSize, LengthSpec};
use nana_ui_runtime::{
    DocumentId, Entity, IconVisual, LayoutViewport, ListItem, ListItemSlots, MutationQueue, Select,
    SelectOption, StableNodeId, Stack,
};
use nana_ui_scene::ScenePrimitiveKind;

fn flush(document: &mut RuntimeDocument) {
    let id = document.document();
    document
        .flush_with(|context, work| {
            if !work.layout_frontier_seeds.is_empty() {
                context.layout_document(id, LayoutViewport::new(480.0, 2_400.0))?;
            }
            Ok(())
        })
        .unwrap();
}

/// Every text the scene paints for `node`.
fn texts(document: &RuntimeDocument, node: StableNodeId) -> Vec<String> {
    document
        .scene()
        .primitives()
        .filter(|primitive| primitive.node == node)
        .filter_map(|primitive| match &primitive.kind {
            ScenePrimitiveKind::Text { content, .. } => Some(content.to_string()),
            _ => None,
        })
        .collect()
}

fn mount<C: nana_ui_runtime::ComponentView>(
    document: &mut RuntimeDocument,
    component: C,
) -> Entity<C> {
    let id = document.document();
    let root = document
        .context_mut()
        .create_component(id, Stack::column(4.0))
        .unwrap();
    let entity = document
        .context_mut()
        .create_detached_component(id, component)
        .unwrap();
    document.context_mut().append_child(root, entity).unwrap();
    flush(document);
    entity
}

#[test]
fn a_rows_note_paints_after_its_label() {
    let mut document = RuntimeDocument::new(DocumentId::new(1).unwrap());
    let row = mount(
        &mut document,
        ListItem::new("角度X")
            .note("ParamAngleX")
            .detail("头部左右转"),
    );
    let texts = texts(&document, row.stable_id());
    for text in ["角度X", "ParamAngleX", "头部左右转"] {
        assert!(
            texts.iter().any(|painted| painted == text),
            "{text} in {texts:?}"
        );
    }
}

#[test]
fn a_long_select_menu_keeps_every_row_and_its_hints() {
    let mut document = RuntimeDocument::new(DocumentId::new(1).unwrap());
    let mut select = Select::new(Some("0")).size(ControlSize::Small);
    select.options = (0..41)
        .map(|index| {
            SelectOption::new(index.to_string(), format!("Option {index}"))
                .hint(format!("H{index}"))
        })
        .collect();
    let select = mount(&mut document, select);
    document.context_mut().toggle_select(select).unwrap();
    flush(&mut document);
    // The 31st row's highlight once took the first row's label slot.
    document
        .context_mut()
        .update_component(select, |select, _| select.menu.highlighted = Some(30))
        .unwrap();
    flush(&mut document);
    let texts = texts(&document, select.stable_id());
    for text in ["Option 0", "Option 30", "Option 40", "H0", "H30", "H40"] {
        assert!(
            texts.iter().any(|painted| painted == text),
            "{text} in {texts:?}"
        );
    }
    // The field shows the chosen option's hint after its label.
    assert_eq!(
        texts.iter().filter(|painted| *painted == "H0").count(),
        2,
        "the field's hint and its menu row's: {texts:?}"
    );
}

/// The fill spans painted over `text` for `node`.
fn spans_of(
    document: &RuntimeDocument,
    node: StableNodeId,
    text: &str,
) -> Vec<nana_ui_scene::SceneTextSpan> {
    document
        .scene()
        .primitives()
        .filter(|primitive| primitive.node == node)
        .find_map(|primitive| match &primitive.kind {
            ScenePrimitiveKind::Text { content, spans, .. } if content.as_ref() == text => {
                Some(spans.clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{text} in {:?}", texts(document, node)))
}

#[test]
fn styled_option_rows_paint_their_fill_spans_beside_their_hints() {
    use nana_ui_core::{PaintColor, RichSpanStyle, RichText};
    let red = PaintColor::Srgb {
        rgba: [1.0, 0.0, 0.0, 1.0],
    };
    let styled = RichText::new("Red one").with_span(0..3, RichSpanStyle::new().color(red));

    let mut document = RuntimeDocument::new(DocumentId::new(1).unwrap());
    let mut select = Select::new(Some("plain")).size(ControlSize::Small);
    select.options = vec![
        SelectOption::new("plain", "Plain"),
        SelectOption::new("red", "ignored")
            .content(styled.clone())
            .hint("H"),
    ];
    assert_eq!(select.options[1].label.as_ref(), "Red one");
    let select = mount(&mut document, select);
    document.context_mut().toggle_select(select).unwrap();
    flush(&mut document);
    let spans = spans_of(&document, select.stable_id(), "Red one");
    assert!(
        spans
            .iter()
            .any(|span| (span.start, span.end, span.color) == (0, 3, red)),
        "{spans:?}"
    );
    assert!(texts(&document, select.stable_id()).contains(&"H".to_owned()));

    let menu = mount(
        &mut document,
        nana_ui_runtime::ContextMenu::new(24.0, 36.0)
            .items([nana_ui_runtime::ContextMenuItem::new("red", "ignored")
                .content(styled)
                .hint("Ctrl+R")])
            .open(true),
    );
    let spans = spans_of(&document, menu.stable_id(), "Red one");
    assert!(
        spans
            .iter()
            .any(|span| (span.start, span.end, span.color) == (0, 3, red)),
        "{spans:?}"
    );
    // The hint is its own quieter text, not folded into the label.
    let texts = texts(&document, menu.stable_id());
    assert!(texts.contains(&"Ctrl+R".to_owned()), "{texts:?}");
    assert!(!texts.iter().any(|text| text.contains('·')), "{texts:?}");
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "option rows paint fill colour only")]
fn option_rows_refuse_spans_they_cannot_shape() {
    use nana_ui_core::{RichSpanStyle, RichText};
    let _ = SelectOption::new("big", "Big")
        .content(RichText::new("Big").with_span(0..3, RichSpanStyle::new().size(20.0)));
}

/// A row 40px tall with an icon before a content slot `height` tall.
fn row_beside_content(height: f32) -> (RuntimeDocument, Entity<Stack>, StableNodeId, StableNodeId) {
    let mut document = RuntimeDocument::new(DocumentId::new(1).unwrap());
    let mut row = ListItem::new("Document");
    row.style.layout_mut().width = Some(LengthSpec::Px(300.0));
    row.style.layout_mut().height = Some(LengthSpec::Px(40.0));
    let row = mount(&mut document, row);
    let id = document.document();
    let context = document.context_mut();
    let icon = context
        .create_detached_component(
            id,
            Stack::row(0.0)
                .width(LengthSpec::Px(16.0))
                .height(LengthSpec::Px(16.0)),
        )
        .unwrap()
        .stable_id();
    let mut content = Stack::row(0.0)
        .width(LengthSpec::Px(100.0))
        .height(LengthSpec::Px(height));
    // Centred, a taller slot would keep the line the icon stands on.
    content.layout_mut().align_self = Some(AlignSpec::Start);
    let content = context.create_detached_component(id, content).unwrap();
    context
        .set_list_item_slots(
            row,
            ListItemSlots {
                leading: Some(icon),
                content: Some(content.stable_id()),
                trailing: None,
            },
        )
        .unwrap();
    let mut queue = MutationQueue::new();
    queue.set_widget_visual(
        icon,
        Some(IconVisual {
            icon: nana_ui::icons::Icons::Add,
            size: 16.0,
            tooltip: None,
        }),
    );
    context.commit_mutations(queue).unwrap();
    flush(&mut document);
    (document, content, row.stable_id(), icon)
}

/// Where the scene paints the icon of `node`.
fn icon_y(document: &RuntimeDocument, node: StableNodeId) -> f32 {
    let scene = document.scene();
    let icon = scene
        .primitives()
        .find(|primitive| {
            primitive.node == node && matches!(primitive.kind, ScenePrimitiveKind::Icon { .. })
        })
        .expect("the icon is painted");
    scene.primitive_layout_bounds(icon).y
}

/// A row's icon goes by the box of the row's content slot, so a slot that
/// alone changes its height, in a row that keeps its own, moves the icon.
#[test]
fn a_rows_icon_follows_the_content_slot_it_stands_beside() {
    let (mut document, content, row, icon) = row_beside_content(20.0);
    let before = icon_y(&document, icon);
    let row_box = document.context().world().layout_box(row);
    document
        .context_mut()
        .update_component(content, |stack, _| {
            stack.layout_mut().height = Some(LengthSpec::Px(30.0));
        })
        .unwrap();
    flush(&mut document);
    assert_eq!(document.context().world().layout_box(row), row_box);

    let (cold, _, _, cold_icon) = row_beside_content(30.0);
    assert_ne!(icon_y(&cold, cold_icon), before, "the slot's box counts");
    assert_eq!(icon_y(&document, icon), icon_y(&cold, cold_icon));
}
