use crate::{TerminalEvent, TerminalScreen, TerminalView};
use nana_ui_core::LogicalRect;
use nana_ui_input::{CompositionInput, TextInputPurpose};
use nana_ui_runtime::__framework::test_input::{Gesture, KeyFixture, TestInput};
use nana_ui_runtime::{AppContext, DocumentId, Entity, InputModifiers};
use std::sync::{Arc, Mutex};

fn terminal_fixture() -> (
    AppContext,
    DocumentId,
    Entity<TerminalView>,
    Arc<Mutex<Vec<TerminalEvent>>>,
) {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let terminal = context
        .create_component(document, TerminalView::new(TerminalScreen::blank(4, 2)))
        .unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let observed = events.clone();
    context
        .on(terminal, move |_, event: &TerminalEvent, _| {
            observed.lock().unwrap().push(event.clone())
        })
        .unwrap();
    context.focus_node(document, terminal.stable_id()).unwrap();
    (context, document, terminal, events)
}

fn typed(key: &str, text: Option<&str>) -> Gesture {
    Gesture::from(KeyFixture {
        pressed: true,
        key: key.into(),
        text: text.map(str::to_owned),
        code: key.into(),
        repeat: false,
        modifiers: InputModifiers::default(),
    })
}

#[test]
fn terminal_ime_preedit_does_not_send_until_commit_and_focus_is_scoped() {
    let (mut context, document, _terminal, events) = terminal_fixture();
    let mut adapter = TestInput::default();
    assert!(
        adapter
            .dispatch_ime(
                &mut context,
                document,
                &CompositionInput::Update {
                    text: "zhong".into(),
                    selection: None
                }
            )
            .unwrap()
            .prevent_default
    );
    assert!(events.lock().unwrap().is_empty());
    assert!(
        adapter
            .dispatch_ime(
                &mut context,
                document,
                &CompositionInput::Commit("中文".into())
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        events.lock().unwrap().as_slice(),
        &[TerminalEvent::Input("中文".as_bytes().to_vec())]
    );
    let editor = context
        .create_component(document, nana_ui_runtime::TextInput::new(""))
        .unwrap();
    context.focus_node(document, editor.stable_id()).unwrap();
    adapter
        .dispatch_ime(
            &mut context,
            document,
            &CompositionInput::Commit("字".into()),
        )
        .unwrap();
    assert_eq!(events.lock().unwrap().len(), 1);
}

/// A key and the text it types arrive as two events. A printable key sends
/// nothing itself and its text is typed once; a key the terminal encodes
/// itself (Enter) sends its bytes, and the text naming that press is
/// dropped, so the terminal never sees `\r` twice.
#[test]
fn a_terminal_types_each_key_once() {
    let (mut context, document, _terminal, events) = terminal_fixture();
    let mut adapter = TestInput::default();
    adapter
        .dispatch(&mut context, document, &typed("a", Some("a")))
        .unwrap();
    adapter
        .dispatch(&mut context, document, &typed("Enter", Some("\r")))
        .unwrap();
    assert_eq!(
        events.lock().unwrap().as_slice(),
        &[
            TerminalEvent::Input(b"a".to_vec()),
            TerminalEvent::Input(b"\r".to_vec()),
        ]
    );
}

fn paste_chord() -> Gesture {
    Gesture::from(KeyFixture {
        pressed: true,
        key: "v".into(),
        text: None,
        code: "KeyV".into(),
        repeat: false,
        modifiers: InputModifiers {
            meta: true,
            ..InputModifiers::default()
        },
    })
}

/// Copy and paste chords reach the terminal through the host clipboard,
/// at the terminal's place in the key chain.
#[test]
fn terminal_paste_reads_the_host_clipboard() {
    let (mut context, document, _terminal, events) = terminal_fixture();
    let mut adapter = TestInput::with_clipboard("ls");
    let paste = paste_chord();
    assert!(
        adapter
            .dispatch(&mut context, document, &paste)
            .unwrap()
            .handled
    );
    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .any(|event| matches!(event, TerminalEvent::Input(bytes) if bytes.ends_with(b"ls")))
    );
}

#[test]
fn a_bracketed_paste_holds_only_the_marks_of_the_terminal() {
    let (mut context, document, terminal, events) = terminal_fixture();
    context
        .update_component(terminal, |view, _| view.screen.bracketed_paste = true)
        .unwrap();
    for (pasted, sent) in [
        ("one\x1b[201~two\x1b[200~", "onetwo"),
        ("one\u{9b}201~two\u{9b}200~", "onetwo"),
        ("one\x1b[20\x1b[201~1~two", "onetwo"),
        ("one\x1b[2\x1b[2\u{9b}200~01~01~two", "onetwo"),
        (
            "~/a\r\n\t中文\n\x1b[31m[201~\r",
            "~/a\r\n\t中文\n\x1b[31m[201~\r",
        ),
    ] {
        events.lock().unwrap().clear();
        TestInput::with_clipboard(pasted)
            .dispatch(&mut context, document, &paste_chord())
            .unwrap();
        assert_eq!(
            events.lock().unwrap().as_slice(),
            [TerminalEvent::Input(
                format!("\x1b[200~{sent}\x1b[201~").into_bytes()
            )],
            "{pasted:?}"
        );
    }
}

fn document() -> DocumentId {
    DocumentId::new(1).unwrap()
}

#[cfg(feature = "terminal")]
#[test]
fn a_terminal_anchors_the_ime_at_its_grid_cursor() {
    let mut context = crate::tests::context();
    let mut screen = crate::TerminalScreen::blank(10, 4);
    screen.cursor = Some(crate::TerminalCursor {
        position: crate::TerminalPosition { row: 2, column: 3 },
        shape: crate::TerminalCursorShape::Bar,
        visible: true,
    });
    let terminal = context
        .create_component(document(), crate::TerminalView::new(screen))
        .unwrap();
    let mut layout = nana_ui_runtime::MutationQueue::new();
    layout.write_layout(
        terminal.stable_id(),
        nana_ui_runtime::LayoutBox {
            x: 10.0,
            y: 20.0,
            width: 80.0,
            height: 72.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context
        .focus_node(document(), terminal.stable_id())
        .unwrap();
    let state =
        nana_ui_runtime::__framework::test_state::text_input_context(&context, document()).unwrap();
    assert_eq!(state.purpose, TextInputPurpose::Terminal);
    assert_eq!(
        state.cursor_area,
        Some(LogicalRect::new(34.0, 56.0, 8.0, 18.0))
    );
    assert_eq!(state.surrounding, None);
    context
        .update_component(terminal, |view, _| view.read_only = true)
        .unwrap();
    assert_eq!(
        nana_ui_runtime::__framework::test_state::text_input_context(&context, document()),
        None
    );
}
