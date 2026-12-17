use super::*;

#[cfg(test)]
mod atom_tests {
    use super::*;
    use crate::text_editing::TextCaretIntent;
    use crate::{AppContext, DocumentId, TextAtomSpan};
    use std::sync::Arc;

    fn focused_editor(value: &str) -> (AppContext, DocumentId, Entity<TextArea>, StableNodeId) {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let area = context
            .create_component(document, TextArea::new(value))
            .unwrap();
        let node = area.stable_id();
        context.focus_node(document, node).unwrap();
        (context, document, area, node)
    }

    fn selection_of(context: &AppContext, node: StableNodeId) -> (usize, usize) {
        let state = context.world().text_input(node).unwrap();
        (state.selection.anchor, state.selection.focus)
    }

    #[test]
    fn delete_and_caret_treat_atom_spans_as_one_unit() {
        let value = "ab[chip]cd";
        let atom = TextAtomSpan::new(2, 8);
        let (mut context, document, area, node) = focused_editor(value);
        context
            .update_component(area, |area, _| {
                area.atom_spans = Arc::from([atom.clone()]);
                area.state.selection = TextSelection::caret(8);
            })
            .unwrap();
        assert!(
            context
                .delete_focused_text(document, TextDeleteKind::Backward)
                .unwrap()
        );
        assert_eq!(context.world().text_input(node).unwrap().value, "abcd");
        assert_eq!(selection_of(&context, node), (2, 2));

        context
            .update_component(area, |area, _| {
                area.state.replace_value(value);
                area.atom_spans = Arc::from([atom.clone()]);
                area.state.selection = TextSelection::caret(2);
            })
            .unwrap();
        assert!(
            context
                .move_focused_text_caret(document, TextCaretIntent::Right, false, None)
                .unwrap()
        );
        assert_eq!(selection_of(&context, node), (8, 8));
        assert!(
            context
                .move_focused_text_caret(document, TextCaretIntent::Left, false, None)
                .unwrap()
        );
        assert_eq!(selection_of(&context, node), (2, 2));

        context
            .update_component(area, |area, _| {
                area.state.selection = TextSelection::caret(5);
            })
            .unwrap();
        assert!(context.replace_focused_text(document, "x").unwrap());
        assert_eq!(context.world().text_input(node).unwrap().value, "abxcd");
    }

    #[test]
    fn cutting_into_an_atom_puts_on_the_pasteboard_what_it_deletes() {
        let value = "Hi [bob]!";
        let (mut context, document, area, node) = focused_editor(value);
        context
            .update_component(area, |area, _| {
                area.atom_spans = Arc::from([TextAtomSpan::new(3, 8)]);
                area.state.selection = TextSelection::new(0, 6);
            })
            .unwrap();
        let cut = context.cut_focused_text(document).unwrap();
        assert_eq!(context.world().text_input(node).unwrap().value, "!");
        assert_eq!(
            cut.as_deref(),
            Some("Hi [bob]"),
            "the whole chip, as deleted"
        );
    }

    #[test]
    fn left_and_right_collapse_onto_a_selection_edge_that_touches_an_atom() {
        // A selection ending on a chip: collapsing lands on the selection's
        // edge, not where a caret stepping off the chip would.
        let value = "Hi [bob]";
        let atom = TextAtomSpan::new(3, 8);
        for (anchor, focus, intent, landing) in [
            (0, 8, TextCaretIntent::Left, 0),
            (8, 0, TextCaretIntent::Right, 8),
        ] {
            let (mut context, document, area, node) = focused_editor(value);
            context
                .update_component(area, |area, _| {
                    area.atom_spans = Arc::from([atom.clone()]);
                    area.state.selection = TextSelection::new(anchor, focus);
                })
                .unwrap();
            assert!(
                context
                    .move_focused_text_caret(document, intent, false, None)
                    .unwrap()
            );
            assert_eq!(
                selection_of(&context, node),
                (landing, landing),
                "{intent:?}"
            );
        }
    }

    #[test]
    fn close_focused_text_atom_deletes_the_labeled_unit() {
        let value = "ab[chip]cd";
        let atom = TextAtomSpan::new(2, 8).label("chip").token("file-1");
        let (mut context, document, area, node) = focused_editor(value);
        let closed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = closed.clone();
        context
            .on(area, move |_, event: &crate::TextAtomClosed, _| {
                sink.lock().unwrap().push(event.token.to_string());
            })
            .unwrap();
        context
            .update_component(area, |area, _| {
                area.atom_spans = Arc::from([atom]);
                area.state.selection = TextSelection::caret(8);
            })
            .unwrap();
        assert!(context.close_focused_text_atom(document, "file-1").unwrap());
        assert_eq!(context.world().text_input(node).unwrap().value, "abcd");
        assert_eq!(*closed.lock().unwrap(), vec!["file-1".to_string()]);
    }
}

#[cfg(test)]
mod read_only_tests {
    use super::*;
    fn editor(value: &str) -> (AppContext, DocumentId, Entity<TextArea>) {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let area = context
            .create_component(document, TextArea::new(value).code_editor(true))
            .unwrap();
        context.focus_node(document, area.stable_id()).unwrap();
        (context, document, area)
    }
    #[test]
    fn read_only_text_area_keeps_focus_find_selection_copy_and_other_view_independence() {
        let (mut context, document, area) = editor("猫 and 猫");
        let other = context
            .create_component(document, TextArea::new("猫 and 猫").read_only(true))
            .unwrap();
        context
            .update_component(area, |area, _| area.read_only = true)
            .unwrap();
        assert_eq!(context.world().focused(document), Some(area.stable_id()));
        assert!(
            !context
                .world()
                .accessibility(area.stable_id())
                .unwrap()
                .editable
        );
        assert!(
            !context
                .world()
                .accessibility(area.stable_id())
                .unwrap()
                .disabled
        );
        assert!(context.select_all_focused_text(document).unwrap());
        assert_eq!(
            context.focused_selected_text(document).as_deref(),
            Some("猫 and 猫")
        );
        assert!(!context.replace_text_area_selection(area, "new").unwrap());
        assert!(
            !context
                .delete_focused_text(document, TextDeleteKind::Backward)
                .unwrap()
        );
        assert!(!context.insert_focused_text_newline(document).unwrap());
        assert!(context.cut_focused_text(document).unwrap().is_none());
        assert_eq!(
            context.read(area, |area| area.state.value.clone()).unwrap(),
            "猫 and 猫"
        );
        context.focus_node(document, other.stable_id()).unwrap();
        assert_eq!(
            context.read(area, |area| area.state.selection).unwrap(),
            TextSelection::new(0, "猫 and 猫".len())
        );
    }
    #[test]
    fn entering_read_only_cancels_preedit_and_pending_text_drop_without_changing_value() {
        let (mut context, document, area) = editor("alpha beta");
        assert!(
            context
                .set_ime_preedit(document, "候選".into(), Some((0, 6)))
                .unwrap()
        );
        context.text_edit.text_selection_drag = Some(TextSelectionDrag {
            pointer_id: 1,
            node: area.stable_id(),
            kind: TextEditorKind::Area,
            press: (0.0, 0.0),
            source: (0, 5),
            active: true,
            copy: false,
            target: Some(10),
        });
        context
            .update_component(area, |area, _| area.read_only = true)
            .unwrap();
        assert!(context.world().ime(area.stable_id()).is_none());
        assert_eq!(context.world().focused(document), Some(area.stable_id()));
        assert!(
            !context
                .set_ime_preedit(document, "new".into(), None)
                .unwrap()
        );
        assert!(!context.commit_ime(document, "候選").unwrap());
        assert!(!context.delete_ime_surrounding(document, 1, 1).unwrap());
        assert!(
            !context
                .text_editor_selection_drop(document, 1, 100.0, 10.0, &mut crate::MeasureTextShaper)
                .unwrap()
        );
        assert!(context.text_edit.text_selection_drag.is_none());
        assert_eq!(
            context.read(area, |area| area.state.value.clone()).unwrap(),
            "alpha beta"
        );
        context
            .update_component(area, |area, _| area.read_only = false)
            .unwrap();
        assert!(context.commit_ime(document, "!").unwrap());
        assert_eq!(
            context.read(area, |area| area.state.value.clone()).unwrap(),
            "alpha beta!"
        );
    }
    #[test]
    fn disabled_text_area_still_loses_focus_and_rejects_selection_and_input() {
        let (mut context, document, area) = editor("alpha");
        context
            .update_component(area, |area, _| {
                area.read_only = true;
                area.disabled = true;
            })
            .unwrap();
        assert_ne!(context.world().focused(document), Some(area.stable_id()));
        context.focus_node(document, area.stable_id()).unwrap();
        assert_ne!(context.world().focused(document), Some(area.stable_id()));
        assert!(!context.select_all_focused_text(document).unwrap());
        assert!(!context.replace_text_area_selection(area, "new").unwrap());
        assert_eq!(
            context.read(area, |area| area.state.value.clone()).unwrap(),
            "alpha"
        );
    }
}
