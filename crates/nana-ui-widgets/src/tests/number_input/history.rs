use crate::NumberInput;
use nana_ui_runtime::{AppContext, DocumentId, TextArea, TextDeleteKind};

fn document() -> DocumentId {
    DocumentId::new(1).unwrap()
}

fn focused_area(cx: &mut AppContext, value: &str) -> nana_ui_runtime::Entity<TextArea> {
    let area = cx
        .create_component(document(), TextArea::new(value))
        .unwrap();
    cx.focus_node(document(), area.stable_id()).unwrap();
    area
}

fn value_of(cx: &AppContext, area: nana_ui_runtime::Entity<TextArea>) -> String {
    cx.read(area, |area| area.state.value.to_string()).unwrap()
}

#[test]
fn a_number_inputs_ime_commit_stays_after_the_next_keystroke() {
    let mut cx = crate::tests::context();
    let input = cx
        .create_component(document(), crate::NumberInput::new(1.0))
        .unwrap();
    let node = input.stable_id();
    cx.focus_node(document(), node).unwrap();
    cx.select_all_focused_text(document()).unwrap();
    cx.set_ime_preedit(document(), "２".into(), None).unwrap();
    assert!(cx.commit_ime(document(), "2").unwrap());
    cx.replace_focused_text(document(), "5").unwrap();
    let component = cx
        .read(input, |input| input.state.value.to_string())
        .unwrap();
    assert_eq!(component, "25", "the commit reached the component");
    assert_eq!(cx.world().text_input(node).unwrap().value, "25");
}

#[test]
fn a_number_inputs_typed_and_ime_drafts_undo_and_redo() {
    for ime in [false, true] {
        let mut cx = crate::tests::context();
        let input = cx
            .create_component(document(), crate::NumberInput::new(1.0))
            .unwrap();
        cx.focus_node(document(), input.stable_id()).unwrap();
        cx.select_all_focused_text(document()).unwrap();
        if ime {
            cx.set_ime_preedit(document(), "４２".into(), None).unwrap();
            assert!(cx.commit_ime(document(), "42").unwrap());
        } else {
            cx.replace_focused_text(document(), "4").unwrap();
            cx.replace_focused_text(document(), "2").unwrap();
        }
        let draft = |cx: &AppContext| {
            cx.read(input, |input| input.state.value.to_string())
                .unwrap()
        };
        assert_eq!(draft(&cx), "42");

        assert!(cx.undo_focused_text(document()).unwrap(), "ime: {ime}");
        assert_eq!(draft(&cx), "1", "one run of edits, one step");
        let selection = cx.read(input, |input| input.state.selection).unwrap();
        assert_eq!(
            (selection.anchor, selection.focus),
            (0, 1),
            "undo restores the selection the edit replaced"
        );
        assert!(cx.redo_focused_text(document()).unwrap());
        assert_eq!(draft(&cx), "42");

        // Typing never committed a number, so redo restores none: the
        // draft is still pending until Enter or blur.
        assert_eq!(cx.read(input, crate::NumberInput::value).unwrap(), 1.0);
        assert!(NumberInput::commit_focused(&mut cx, document()).unwrap());
        assert_eq!(cx.read(input, crate::NumberInput::value).unwrap(), 42.0);
    }
}

fn focused_number(
    cx: &mut AppContext,
    input: crate::NumberInput,
) -> nana_ui_runtime::Entity<crate::NumberInput> {
    let input = cx.create_component(document(), input).unwrap();
    cx.focus_node(document(), input.stable_id()).unwrap();
    input
}

fn draft_of(cx: &AppContext, input: nana_ui_runtime::Entity<crate::NumberInput>) -> String {
    cx.read(input, |input| input.state.value.to_string())
        .unwrap()
}

#[test]
fn a_number_step_is_its_own_undo_step_between_typing_runs() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(2.0));
    cx.replace_focused_text(document(), "1").unwrap();
    // The step starts from the typed draft, not the committed 2.
    assert!(NumberInput::step_focused(&mut cx, document(), 1).unwrap());
    assert_eq!(draft_of(&cx, input), "22");
    assert_eq!(cx.read(input, crate::NumberInput::value).unwrap(), 22.0);
    cx.replace_focused_text(document(), "4").unwrap();
    assert_eq!(draft_of(&cx, input), "224");

    // Typing after the step does not merge into the typing before it.
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!(draft_of(&cx, input), "22");
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!(draft_of(&cx, input), "21");
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!(draft_of(&cx, input), "2");
    for draft in ["21", "22", "224"] {
        assert!(cx.redo_focused_text(document()).unwrap());
        assert_eq!(draft_of(&cx, input), draft);
    }
}

#[test]
fn undoing_a_step_takes_the_number_back_with_the_draft() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(1.0));
    let value = |cx: &AppContext| cx.read(input, crate::NumberInput::value).unwrap();
    for _ in 0..3 {
        NumberInput::step_focused(&mut cx, document(), 1).unwrap();
    }
    assert_eq!(value(&cx), 4.0);
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!((draft_of(&cx, input).as_str(), value(&cx)), ("1", 1.0));
    // Escape has nothing to revert: it does not redo the step.
    assert!(!NumberInput::revert_focused(&mut cx, document()).unwrap());
    assert_eq!((draft_of(&cx, input).as_str(), value(&cx)), ("1", 1.0));
    assert!(cx.redo_focused_text(document()).unwrap());
    assert_eq!((draft_of(&cx, input).as_str(), value(&cx)), ("4", 4.0));
}

#[test]
fn undo_restores_the_number_the_field_held_not_one_read_from_the_draft() {
    // An empty draft: nothing to read a number from.
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(5.0));
    let value = |cx: &AppContext| cx.read(input, crate::NumberInput::value).unwrap();
    cx.select_all_focused_text(document()).unwrap();
    cx.delete_focused_text(document(), TextDeleteKind::Backward)
        .unwrap();
    assert!(NumberInput::step_focused(&mut cx, document(), 1).unwrap());
    assert_eq!((draft_of(&cx, input).as_str(), value(&cx)), ("6", 6.0));
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!((draft_of(&cx, input).as_str(), value(&cx)), ("", 5.0));

    // A pending draft the user never committed: undo does not commit it.
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(2.0));
    let value = |cx: &AppContext| cx.read(input, crate::NumberInput::value).unwrap();
    cx.replace_focused_text(document(), "1").unwrap();
    assert!(NumberInput::step_focused(&mut cx, document(), 1).unwrap());
    assert_eq!(value(&cx), 22.0);
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!((draft_of(&cx, input).as_str(), value(&cx)), ("21", 2.0));
}

#[test]
fn a_controlled_echo_of_the_held_number_keeps_the_draft_and_its_history() {
    let mut cx = crate::tests::context();
    let input = focused_number(
        &mut cx,
        crate::NumberInput::new(1.0)
            .range(0.0, 10.0)
            .step(0.5)
            .precision(1),
    );
    cx.select_all_focused_text(document()).unwrap();
    cx.replace_focused_text(document(), "7.3").unwrap();
    assert!(NumberInput::commit_focused(&mut cx, document()).unwrap());
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!(draft_of(&cx, input), "7.3");
    let held = cx.read(input, crate::NumberInput::value).unwrap();
    // The application writes back the number it was just told about.
    assert!(!NumberInput::set_value(&mut cx, input, held).unwrap());
    assert_eq!(draft_of(&cx, input), "7.3");
    assert!(
        cx.can_redo_text(input.stable_id()),
        "redo survives the echo"
    );
}

#[test]
fn undoing_after_a_commit_that_kept_its_text_goes_back_to_the_typing() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(1.0));
    let value = |cx: &AppContext| cx.read(input, crate::NumberInput::value).unwrap();
    cx.replace_focused_text(document(), "5").unwrap();
    assert!(NumberInput::commit_focused(&mut cx, document()).unwrap());
    assert_eq!((draft_of(&cx, input).as_str(), value(&cx)), ("15", 15.0));
    // One undo, visible: the draft and the number both go back.
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!((draft_of(&cx, input).as_str(), value(&cx)), ("1", 1.0));
    // Nothing pending is left for a blur to commit over the undo.
    assert!(!NumberInput::commit_focused(&mut cx, document()).unwrap());
    assert_eq!(value(&cx), 1.0);
}

#[test]
fn a_step_run_that_ends_where_it_began_leaves_no_undo_step() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(1.0));
    cx.replace_focused_text(document(), "0").unwrap();
    nana_ui_runtime::__framework::cx_seal_editor_history(&mut cx, input.stable_id());
    assert!(NumberInput::step_focused(&mut cx, document(), 1).unwrap());
    assert!(NumberInput::step_focused(&mut cx, document(), -1).unwrap());
    assert_eq!(draft_of(&cx, input), "10");
    // The next undo takes back the typing, not an empty step.
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!(draft_of(&cx, input), "1");
}

#[test]
fn a_dropped_step_run_leaves_its_number_on_the_step_before_it() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(1.0));
    let value = |cx: &AppContext| cx.read(input, crate::NumberInput::value).unwrap();
    cx.replace_focused_text(document(), "0").unwrap();
    assert!(NumberInput::step_focused(&mut cx, document(), 1).unwrap());
    assert!(NumberInput::step_focused(&mut cx, document(), -1).unwrap());
    assert_eq!((draft_of(&cx, input).as_str(), value(&cx)), ("10", 10.0));
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!((draft_of(&cx, input).as_str(), value(&cx)), ("1", 1.0));
    // Redo returns to what the field held, number included.
    assert!(cx.redo_focused_text(document()).unwrap());
    assert_eq!((draft_of(&cx, input).as_str(), value(&cx)), ("10", 10.0));
}

#[test]
fn a_step_run_back_to_its_text_spends_no_undo_even_when_the_caret_moved() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(100.0).range(0.0, 200.0));
    assert!(NumberInput::step_focused(&mut cx, document(), -1).unwrap());
    assert!(NumberInput::step_focused(&mut cx, document(), 1).unwrap());
    assert_eq!(draft_of(&cx, input), "100");
    assert!(!cx.can_undo_text(input.stable_id()));
}

#[test]
fn a_number_change_that_keeps_the_text_is_an_undo_boundary() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(5.0).range(0.0, 10.3));
    let value = |cx: &AppContext| cx.read(input, crate::NumberInput::value).unwrap();
    cx.select_all_focused_text(document()).unwrap();
    cx.replace_focused_text(document(), "10").unwrap();
    // Up from 10 would clamp to 10.3 and snap back: no step at all.
    assert!(!NumberInput::step_focused(&mut cx, document(), 1).unwrap());
    assert_eq!(value(&cx), 5.0);
    // A commit moves the number and keeps the text.
    assert!(NumberInput::commit_focused(&mut cx, document()).unwrap());
    assert_eq!((draft_of(&cx, input).as_str(), value(&cx)), ("10", 10.0));
    assert!(NumberInput::step_focused(&mut cx, document(), -1).unwrap());
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!((draft_of(&cx, input).as_str(), value(&cx)), ("10", 10.0));
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!((draft_of(&cx, input).as_str(), value(&cx)), ("5", 5.0));
}

#[test]
fn a_restored_number_follows_the_fields_current_bounds() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(1.0).range(0.0, 10.0));
    cx.select_all_focused_text(document()).unwrap();
    cx.replace_focused_text(document(), "8").unwrap();
    assert!(NumberInput::commit_focused(&mut cx, document()).unwrap());
    assert!(cx.undo_focused_text(document()).unwrap());
    cx.update_component(input, |input, _| input.spec.maximum = Some(5.0))
        .unwrap();
    assert!(cx.redo_focused_text(document()).unwrap());
    assert_eq!(cx.read(input, crate::NumberInput::value).unwrap(), 5.0);
}

#[test]
fn typing_never_inserts_command_control_characters() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(1.0));
    for text in ["\r", "\u{1b}", "\u{8}", "2\r"] {
        assert!(
            !cx.replace_focused_text(document(), text).unwrap(),
            "{text:?}"
        );
    }
    assert_eq!(draft_of(&cx, input), "1");
    let area = focused_area(&mut cx, "");
    assert!(cx.replace_focused_text(document(), "a\tb\nc").unwrap());
    assert_eq!(value_of(&cx, area), "a\tb\nc");
}

#[test]
fn a_number_move_on_a_cleared_history_can_still_be_undone() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(1.0));
    let value = |cx: &AppContext| cx.read(input, crate::NumberInput::value).unwrap();
    cx.replace_focused_text(document(), "5").unwrap();
    cx.clear_text_history(input.stable_id()).unwrap();
    // The commit keeps the text "15" and moves the number 1 -> 15.
    assert!(NumberInput::commit_focused(&mut cx, document()).unwrap());
    assert_eq!(value(&cx), 15.0);
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!((draft_of(&cx, input).as_str(), value(&cx)), ("15", 1.0));
}

#[test]
fn a_number_draft_never_takes_control_characters() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(1.0));
    // The newline or tab a host reports with Enter or Tab.
    assert!(!cx.replace_focused_text(document(), "\n").unwrap());
    assert!(!cx.replace_focused_text(document(), "\t").unwrap());
    assert_eq!(draft_of(&cx, input), "1");
    // A pasted cell keeps its number and loses its line break.
    cx.select_all_focused_text(document()).unwrap();
    assert!(cx.paste_focused_text(document(), "12\r\n").unwrap());
    assert_eq!(draft_of(&cx, input), "12");
}

#[test]
fn a_draft_past_an_off_grid_maximum_commits_what_it_shows() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(5.0).range(0.0, 10.3));
    let value = |cx: &AppContext| cx.read(input, crate::NumberInput::value).unwrap();
    cx.select_all_focused_text(document()).unwrap();
    cx.replace_focused_text(document(), "11").unwrap();
    assert!(NumberInput::commit_focused(&mut cx, document()).unwrap());
    assert_eq!((draft_of(&cx, input).as_str(), value(&cx)), ("10", 10.0));
    // Settled: a second commit and a controlled echo move nothing.
    assert!(!NumberInput::commit_focused(&mut cx, document()).unwrap());
    assert!(!NumberInput::set_value(&mut cx, input, 10.0).unwrap());
    assert!(cx.can_undo_text(input.stable_id()));
    // Up from a draft past the reachable maximum does not go down.
    cx.select_all_focused_text(document()).unwrap();
    cx.replace_focused_text(document(), "10.6").unwrap();
    assert!(!NumberInput::step_focused(&mut cx, document(), 1).unwrap());
    assert_eq!(value(&cx), 10.0);
}

#[test]
fn an_ime_commit_into_a_number_draft_drops_control_characters() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(5.0));
    assert!(cx.commit_ime(document(), "1\n").unwrap());
    assert_eq!(draft_of(&cx, input), "51");
}

#[test]
fn a_composition_owns_a_number_draft_until_it_ends() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(1.0));
    cx.replace_focused_text(document(), "5").unwrap();
    cx.set_ime_preedit(document(), "ｘ".into(), None).unwrap();
    assert!(!NumberInput::step_focused(&mut cx, document(), 1).unwrap());
    assert!(!NumberInput::revert_focused(&mut cx, document()).unwrap());
    assert!(
        !cx.apply_accessibility_action(
            document(),
            nana_ui_runtime::AccessibilityActionRequest {
                target: input.stable_id(),
                action: nana_ui_runtime::AccessibilityAction::SetValue("7".into()),
            },
        )
        .unwrap()
    );
    assert_eq!(draft_of(&cx, input), "15");
    assert_eq!(cx.read(input, crate::NumberInput::value).unwrap(), 1.0);
    // Nor does an explicit commit write under the live preedit.
    assert!(!NumberInput::commit_focused(&mut cx, document()).unwrap());
    assert_eq!(cx.read(input, crate::NumberInput::value).unwrap(), 1.0);
    // Leaving the field cancels the composition and settles the draft.
    assert!(cx.clear_focus(document()).unwrap());
    assert!(cx.world().ime(input.stable_id()).is_none());
    assert_eq!(draft_of(&cx, input), "15");
    assert_eq!(cx.read(input, crate::NumberInput::value).unwrap(), 15.0);
}

#[test]
fn a_run_of_number_steps_is_one_undo_step() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(2.0));
    cx.replace_focused_text(document(), "1").unwrap();
    // A held arrow key: many steps, one entry.
    for _ in 0..50 {
        assert!(NumberInput::step_focused(&mut cx, document(), 1).unwrap());
    }
    assert_eq!(draft_of(&cx, input), "71");
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!(draft_of(&cx, input), "21", "the whole run undoes at once");
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!(draft_of(&cx, input), "2", "then the typing before it");
}

#[test]
fn a_commit_splits_the_step_runs_around_it() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(1.0));
    for _ in 0..3 {
        NumberInput::step_focused(&mut cx, document(), 1).unwrap();
    }
    // The draft already reads 4: the commit rewrites nothing.
    assert!(!NumberInput::commit_focused(&mut cx, document()).unwrap());
    for _ in 0..2 {
        NumberInput::step_focused(&mut cx, document(), 1).unwrap();
    }
    assert_eq!(draft_of(&cx, input), "6");
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!(draft_of(&cx, input), "4", "undo stops at the commit");
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!(draft_of(&cx, input), "1");
}

#[test]
fn an_escape_that_reverts_nothing_still_splits_step_runs() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(1.0));
    for _ in 0..3 {
        NumberInput::step_focused(&mut cx, document(), 1).unwrap();
    }
    assert!(!NumberInput::revert_focused(&mut cx, document()).unwrap());
    for _ in 0..2 {
        NumberInput::step_focused(&mut cx, document(), 1).unwrap();
    }
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!(draft_of(&cx, input), "4", "undo stops at the Escape");
}

#[test]
fn committing_and_reverting_a_number_draft_are_undo_steps() {
    let mut cx = crate::tests::context();
    let input = focused_number(
        &mut cx,
        crate::NumberInput::new(1.0)
            .range(0.0, 10.0)
            .step(0.5)
            .precision(1),
    );
    cx.select_all_focused_text(document()).unwrap();
    cx.replace_focused_text(document(), "7.3").unwrap();
    assert!(NumberInput::commit_focused(&mut cx, document()).unwrap());
    assert_eq!(draft_of(&cx, input), "7.5");
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!(draft_of(&cx, input), "7.3", "undo takes back the snap");
    assert!(cx.redo_focused_text(document()).unwrap());
    assert_eq!(draft_of(&cx, input), "7.5", "redo brings the snapped draft");

    cx.replace_focused_text(document(), "9").unwrap();
    assert!(NumberInput::revert_focused(&mut cx, document()).unwrap());
    assert_eq!(draft_of(&cx, input), "7.5");
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!(
        draft_of(&cx, input),
        "7.59",
        "undo takes back the revert alone"
    );
}

#[test]
fn an_application_number_write_over_a_matching_draft_clears_the_history() {
    // The draft already reads the number the application writes, so the
    // text does not change, but the committed number does.
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(1.0));
    cx.select_all_focused_text(document()).unwrap();
    cx.replace_focused_text(document(), "5").unwrap();
    assert!(NumberInput::set_value(&mut cx, input, 5.0).unwrap());
    assert_eq!(draft_of(&cx, input), "5");
    assert!(!cx.can_undo_text(input.stable_id()));
    assert!(!cx.undo_focused_text(document()).unwrap());
}

#[test]
fn an_application_number_write_clears_the_draft_history() {
    let mut cx = crate::tests::context();
    let input = focused_number(&mut cx, crate::NumberInput::new(1.0));
    cx.replace_focused_text(document(), "5").unwrap();
    assert!(cx.can_undo_text(input.stable_id()));
    assert!(NumberInput::set_value(&mut cx, input, 50.0).unwrap());
    assert!(
        !cx.can_undo_text(input.stable_id()),
        "undo must not bring a draft back over the application's value"
    );
    assert!(!cx.undo_focused_text(document()).unwrap());
    assert_eq!(draft_of(&cx, input), "50");
}
