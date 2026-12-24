use nana_ui_runtime::view::widget;
use nana_ui_runtime::{AppContext, DocumentId, Entity, StableNodeId, Stack};

/// Assemblers run on every write and re-append their parts in order.
#[test]
fn rewriting_an_assembled_composite_with_its_own_values_is_no_work() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let tab = context
        .create_component(document, crate::FileTab::new("main.rs"))
        .unwrap();
    let path = context
        .create_component(document, crate::PathField::new("/tmp"))
        .unwrap();
    // Creation does not assemble; the first write does.
    context.reproject_component(tab).unwrap();
    context.reproject_component(path).unwrap();
    let _ = context.take_system_work();
    let generation = context.world().generation();

    context
        .update_component(tab, |tab, _| tab.label = "main.rs".into())
        .unwrap();
    context
        .update_component(path, |path, _| path.value = "/tmp".into())
        .unwrap();
    context.reproject_component(tab).unwrap();
    context.reproject_component(path).unwrap();

    assert_eq!(context.world().generation(), generation);
    assert!(context.take_system_work().is_empty());
}

fn setup() -> (AppContext, DocumentId, StableNodeId) {
    let mut cx = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let parent = cx.create_component(document, Stack::column(0.0)).unwrap();
    (cx, document, parent.stable_id())
}

fn node<C: nana_ui_runtime::ComponentView>(
    cx: &AppContext,
    root: StableNodeId,
    path: &str,
) -> Entity<C> {
    let id = cx
        .resolve_assembly_path(root, path)
        .unwrap_or_else(|| panic!("no node at {path}"));
    Entity::from_stable_id(id)
}

fn children(cx: &AppContext, id: StableNodeId) -> Vec<StableNodeId> {
    cx.world().node(id).unwrap().children.to_vec()
}

#[test]
fn a_leaf_composite_a_view_builds_is_assembled() {
    let (mut cx, _, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            widget(crate::Chip::new("附件").dismissible(true))
        })
        .unwrap();
    let chip = Entity::<crate::Chip>::from_stable_id(view.roots()[0]);
    let close = cx.read(chip, |chip| chip.close).unwrap();
    assert!(close.is_some());
    assert_eq!(children(&cx, chip.stable_id()).len(), 1);
}
