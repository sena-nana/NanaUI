use crate::{ReorderItem, ReorderList};
use nana_ui_runtime::view::{each, entity_ref, signal, text, widget, with_refs};
use nana_ui_runtime::{AppContext, DocumentId, Entity, StableNodeId, Stack};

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

/// A `ReorderList` with live rows reads each row's box from its own
/// children: given to a keyed list as its container, its rows are those
/// children.
#[test]
fn a_keyed_list_inside_a_reorder_list_puts_its_rows_straight_into_it() {
    let (mut cx, document, _) = setup();
    let (_view, list) = cx
        .mount_view_root(document, || {
            let items = signal(vec!["a".to_string(), "b".to_string()]);
            let list = entity_ref::<ReorderList>();
            let rows = ["a", "b"].map(|id| ReorderItem::new(id, id));
            with_refs(
                each(items, |id: &String| id.clone(), |id: String| text(id))
                    .container(widget(ReorderList::new(rows).live_rows(true)).entity_ref(list)),
                list,
            )
        })
        .unwrap();
    let rows = children(&cx, list.stable_id())
        .into_iter()
        .map(|row| cx.world().text(row).unwrap_or("?").to_string())
        .collect::<Vec<_>>();
    assert_eq!(rows, ["a", "b"]);
}
