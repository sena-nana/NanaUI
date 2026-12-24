use nana_ui_runtime::__framework::test_input::{Gesture, KeyFixture, TestInput};
use nana_ui_runtime::{DocumentId, InputModifiers, MutationQueue, Table, TableCell, TableRow};

#[test]
fn keyboard_routes_navigation_from_focused_table_cell() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let table = context.create_component(document, Table::new()).unwrap();
    let first_row = context.create_component(document, TableRow::new()).unwrap();
    let second_row = context.create_component(document, TableRow::new()).unwrap();
    let first = context
        .create_component(document, TableCell::new("one"))
        .unwrap();
    let second = context
        .create_component(document, TableCell::new("two"))
        .unwrap();
    context.append_child(table, first_row).unwrap();
    context.append_child(table, second_row).unwrap();
    context.append_child(first_row, first).unwrap();
    context.append_child(second_row, second).unwrap();
    let mut focus = MutationQueue::new();
    focus.request_focus(document, Some(first.stable_id()));
    context.commit_mutations(focus).unwrap();

    let event = Gesture::from(KeyFixture {
        pressed: true,
        key: "ArrowDown".into(),
        text: None,
        code: "ArrowDown".into(),
        repeat: false,
        modifiers: InputModifiers::default(),
    });
    assert!(
        TestInput::default()
            .dispatch(&mut context, document, &event)
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().focused(document), Some(second.stable_id()));
}
