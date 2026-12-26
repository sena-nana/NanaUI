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

/// A secure [`crate::TextInput`]: bullets on screen, the value everywhere
/// the application looks, and offsets mapped between the two.
#[cfg(test)]
mod secure_tests {
    use super::*;
    use crate::framework::input::TextEditAction;
    use crate::framework::input::test_input::{Gesture, KeyFixture, TestInput};
    use crate::text_editing::TextCaretIntent;
    use crate::{AppContext, DocumentId, LayoutBox, TextContent, TextInput};
    use std::time::Duration;

    /// ASCII, Han, a ZWJ emoji, a combining accent, and word boundaries.
    const SECRET: &str = "ab 密码👩‍💻e\u{301} z";
    const GRAPHEMES: usize = 9;

    /// Seven pixels a scalar, recording every text it is asked about.
    #[derive(Default)]
    struct Recorder(Vec<String>);

    impl crate::TextShaper for Recorder {
        fn shape(
            &mut self,
            _id: StableNodeId,
            text: &TextContent,
            _style: &crate::ComputedStyle,
            _constraints: crate::TextShapeConstraints,
        ) -> crate::TextMetrics {
            self.0.push(text.value.to_string());
            crate::TextMetrics {
                width: text.value.chars().count() as f32 * 7.0,
                height: 16.0,
                ascent: None,
            }
        }
    }

    struct Field {
        cx: AppContext,
        doc: DocumentId,
        input: Entity<TextInput>,
        shaper: Recorder,
    }

    impl Field {
        fn new(input: TextInput, width: f32) -> Self {
            let mut cx = AppContext::new();
            let doc = DocumentId::new(1).unwrap();
            let input = cx.create_component(doc, input).unwrap();
            let node = input.stable_id();
            let mut layout = MutationQueue::new();
            layout.write_layout(
                node,
                LayoutBox {
                    x: 10.0,
                    y: 20.0,
                    width,
                    height: 32.0,
                },
            );
            cx.commit_mutations(layout).unwrap();
            cx.focus_node(doc, node).unwrap();
            let mut field = Self {
                cx,
                doc,
                input,
                shaper: Recorder::default(),
            };
            field.shape();
            field
        }

        fn node(&self) -> StableNodeId {
            self.input.stable_id()
        }

        fn shape(&mut self) {
            let node = self.node();
            self.cx.resolve_styles(&[node]).unwrap();
            self.cx.shape_text(&[node], &mut self.shaper).unwrap();
        }

        fn geometry(&self) -> crate::TextInputGeometry {
            self.cx.world().text_input_geometry(self.node()).unwrap()
        }

        fn drawn(&self) -> String {
            self.geometry().text.content.to_string()
        }

        fn select(&mut self, anchor: usize, focus: usize) {
            self.cx
                .update_component(self.input, |input, _| {
                    input.state.selection = TextSelection::new(anchor, focus)
                })
                .unwrap();
        }

        fn selection(&self) -> (usize, usize) {
            let state = self.cx.world().text_input(self.node()).unwrap();
            (state.selection.anchor, state.selection.focus)
        }

        fn value(&self) -> String {
            self.cx
                .read(self.input, |input| input.state.value.to_string())
                .unwrap()
        }

        /// A press `x` into the drawn text, at `ms`.
        fn press(&mut self, x: f32, ms: u64) {
            let text = self.geometry().text.bounds;
            self.cx
                .text_editor_pointer_press(
                    self.doc,
                    self.input.stable_id(),
                    1,
                    text.x + x,
                    text.y + 2.0,
                    false,
                    false,
                    Duration::from_millis(ms),
                    &mut self.shaper,
                )
                .unwrap();
        }

        fn secure(&mut self, secure: bool) {
            self.cx
                .update_component(self.input, |input, _| input.secure = secure)
                .unwrap();
            self.shape();
        }
    }

    fn boundaries() -> Vec<usize> {
        let mut offsets = vec![0];
        while let Some(next) = crate::text_editing::next_grapheme(SECRET, *offsets.last().unwrap())
        {
            offsets.push(next);
        }
        offsets
    }

    fn key(key: &str) -> Gesture {
        KeyFixture {
            pressed: true,
            key: key.into(),
            text: None,
            code: String::new(),
            repeat: false,
            modifiers: nana_ui_input::InputModifiers {
                control: true,
                ..Default::default()
            },
        }
        .into()
    }

    #[test]
    fn mask_offsets_round_trip_on_every_grapheme() {
        let offsets = boundaries();
        assert_eq!(offsets.len(), GRAPHEMES + 1);
        for (index, &offset) in offsets.iter().enumerate() {
            let masked = crate::text_editing::masked_offset(SECRET, offset);
            assert_eq!(masked, index * "•".len());
            assert_eq!(crate::text_editing::unmasked_offset(SECRET, masked), offset);
        }
    }

    #[test]
    fn a_click_and_a_drag_land_on_the_grapheme_under_the_bullet() {
        let mut field = Field::new(TextInput::new(SECRET).secure(true), 300.0);
        assert_eq!(field.drawn(), "•".repeat(GRAPHEMES));
        for (index, offset) in boundaries().into_iter().enumerate() {
            field.press(index as f32 * 7.0, index as u64 * 1_000);
            field.cx.text_editor_pointer_release(1);
            assert_eq!(field.selection(), (offset, offset), "bullet {index}");
            field.shape();
            let geometry = field.geometry();
            let caret = geometry.caret.unwrap();
            assert!((caret.x - geometry.text.bounds.x - index as f32 * 7.0).abs() < 1.0);
            // The platform's own caret query answers in the same space.
            let rect = field
                .cx
                .focused_text_caret_rect(field.doc, offset, &mut field.shaper)
                .unwrap()
                .unwrap();
            assert!((rect.x - caret.x).abs() < 1.0);
        }

        // Across the emoji: bullets 3 to 6.
        field.press(3.0 * 7.0, 60_000);
        let text = field.geometry().text.bounds;
        field
            .cx
            .text_editor_pointer_drag(
                field.doc,
                1,
                text.x + 6.0 * 7.0,
                text.y + 2.0,
                &mut field.shaper,
            )
            .unwrap();
        let offsets = boundaries();
        assert_eq!(field.selection(), (offsets[3], offsets[6]));
        assert!(
            field.shaper.0.iter().all(|text| !text.contains("密")),
            "the shaper only ever sees bullets"
        );
    }

    #[test]
    fn a_long_secret_scrolls_by_its_bullets() {
        let value = "密".repeat(60);
        let mut field = Field::new(TextInput::new(value.clone()).secure(true), 120.0);
        let geometry = field.geometry();
        assert!(geometry.text.bounds.x < 10.0, "the caret at the end shows");
        let caret = geometry.caret.unwrap();
        assert!(caret.x <= 130.0);
        field.press(caret.x - geometry.text.bounds.x - 14.0, 0);
        assert_eq!(field.selection().1, value.len() - 2 * "密".len());
    }

    #[test]
    fn typing_and_composing_edit_the_value_behind_the_bullets() {
        let mut field = Field::new(TextInput::new("a密b").secure(true), 300.0);
        field.select("a".len(), "a密".len());
        field
            .cx
            .set_ime_preedit(field.doc, "ni".into(), Some((0, 1)))
            .unwrap();
        field.shape();
        assert_eq!(field.drawn(), "••••", "the preedit is masked too");
        let geometry = field.geometry();
        assert!(!geometry.preedit.is_empty());
        let caret = geometry.caret.unwrap();
        assert!((caret.x - geometry.text.bounds.x - 14.0).abs() < 1.0);
        field.cx.commit_ime(field.doc, "你e\u{301}").unwrap();
        field.shape();
        assert_eq!(field.value(), "a你e\u{301}b");
        assert_eq!(field.drawn(), "••••");
        // One bullet, one grapheme.
        field.cx.delete_focused_text_backward(field.doc).unwrap();
        assert_eq!(field.value(), "a你b");
    }

    #[test]
    fn a_secure_field_is_one_word() {
        let mut field = Field::new(TextInput::new(SECRET).secure(true), 300.0);
        let (doc, end) = (field.doc, SECRET.len());
        let middle = boundaries()[5];
        for (intent, landing) in [
            (TextCaretIntent::WordLeft, 0),
            (TextCaretIntent::WordRight, end),
        ] {
            field.select(middle, middle);
            field
                .cx
                .move_focused_text_caret(doc, intent, false, None)
                .unwrap();
            assert_eq!(field.selection(), (landing, landing));
        }
        field.press(21.0, 0);
        field.press(21.0, 100);
        assert_eq!(field.selection(), (0, end), "a double click takes it all");
        field.cx.text_editor_pointer_release(1);

        field.select(middle, middle);
        crate::editor_commands::find::expand_focused_text_selection(&mut field.cx, doc).unwrap();
        assert_eq!(field.selection(), (0, end));

        field.select(middle, middle);
        field
            .cx
            .delete_focused_text(doc, TextDeleteKind::WordBackward)
            .unwrap();
        assert_eq!(field.value(), SECRET[middle..]);
        field
            .cx
            .delete_focused_text(doc, TextDeleteKind::WordForward)
            .unwrap();
        assert_eq!(field.value(), "");
    }

    #[test]
    fn copy_and_cut_leave_a_secure_field_and_the_clipboard_alone() {
        let mut field = Field::new(TextInput::new(SECRET).secure(true), 300.0);
        let (doc, node) = (field.doc, field.node());
        let mut host = TestInput::with_clipboard("before");
        field.cx.select_all_focused_text(doc).unwrap();
        for shortcut in ["c", "x"] {
            host.dispatch(&mut field.cx, doc, &key(shortcut)).unwrap();
            assert_eq!(host.clipboard(), Some("before"));
            assert_eq!(field.value(), SECRET);
        }
        assert_eq!(field.cx.focused_selected_text(doc), None);
        assert_eq!(field.cx.cut_focused_text(doc).unwrap(), None);
        for action in [TextEditAction::Copy, TextEditAction::Cut] {
            assert!(!field.cx.text_edit_action_enabled(node, action));
        }
        assert!(
            field
                .cx
                .text_edit_action_enabled(node, TextEditAction::Paste)
        );
        // Pasting works, and what was pasted stays in.
        host.dispatch(&mut field.cx, doc, &key("v")).unwrap();
        assert_eq!(field.value(), "before");

        field.secure(false);
        field.cx.select_all_focused_text(doc).unwrap();
        host.set_clipboard("");
        host.dispatch(&mut field.cx, doc, &key("c")).unwrap();
        assert_eq!(host.clipboard(), Some("before"));
    }

    #[test]
    fn showing_the_password_keeps_the_value_the_selection_and_the_focus() {
        let mut field = Field::new(TextInput::new(SECRET).secure(true), 300.0);
        let (doc, node) = (field.doc, field.node());
        let offsets = boundaries();
        field.select(offsets[3], offsets[6]);
        let published = |field: &mut Field| {
            let work = field.cx.take_system_work();
            field
                .cx
                .world()
                .project_accessibility_delta(&work)
                .updated
                .into_iter()
                .find(|updated| updated.id == node)
        };
        published(&mut field);
        for secure in [false, true] {
            field.secure(secure);
            let drawn = if secure {
                "•".repeat(GRAPHEMES)
            } else {
                SECRET.to_owned()
            };
            assert_eq!(field.drawn(), drawn);
            assert_eq!(field.value(), SECRET);
            assert_eq!(field.selection(), (offsets[3], offsets[6]));
            assert_eq!(field.cx.world().focused(doc), Some(node));
            let access = published(&mut field).expect("assistive technology hears the switch");
            assert_eq!(access.secure, secure);
            assert_eq!(access.value.as_deref(), (!secure).then_some(SECRET));
        }
    }

    #[test]
    fn dumps_of_a_secure_field_hold_no_plaintext() {
        let mut field = Field::new(TextInput::new("hunter2").secure(true), 300.0);
        let node = field.node();
        let component = field.cx.read(field.input, |input| format!("{input:?}"));
        let scene = format!("{:?}", field.cx.world().extract_nodes(&[node]));
        assert!(!component.unwrap().contains("hunter2"));
        assert!(!scene.contains("hunter2"), "{scene}");
        assert!(scene.contains("•••••••"));
        field.secure(false);
        let component = field.cx.read(field.input, |input| format!("{input:?}"));
        assert!(component.unwrap().contains("hunter2"));
    }
}
