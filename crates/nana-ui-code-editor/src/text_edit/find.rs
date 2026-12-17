//! Multi-cursor, selection expansion, occurrence, and find/replace commands.

use super::TextFindScope;
use super::caret::{EditorGeometry, clamp_focus};
use nana_ui_runtime::__framework::text_editing::{
    CursorEdit, TextCaretIntent, TextSearchOptions, expanded_selection, find_matches,
    find_matches_in_range, find_next_match, find_previous_match, logical_line_range,
    preserve_case_replacement, replace_all_matches_in_range, vertical_caret_focus,
    vertical_caret_focus_logical, word_range_at,
};
use nana_ui_runtime::__framework::{
    EditorEdit, cx_edit_editor, cx_edit_editor_multi, cx_editor_probe_text, cx_editor_state,
    cx_set_text_edit_caret_goal_x, cx_text_edit_selection_expansions_mut,
    cx_unfold_text_folds_containing, cx_world, cx_write_editor_selection,
    cx_write_editor_selections, world_text_input_shape_context,
};
use nana_ui_runtime::{
    AppContext, DocumentId, FrameworkError, TextContent, TextEditOrigin, TextSelection, TextShaper,
};

fn find_scope_range(selection: &TextSelection) -> Option<(usize, usize)> {
    let range = selection.ordered();
    (range.start < range.end).then_some((range.start, range.end))
}

fn find_matches_in_scope(
    value: &str,
    query: &str,
    options: TextSearchOptions,
    scope: TextFindScope,
    selection: &TextSelection,
) -> Vec<std::ops::Range<usize>> {
    match scope {
        TextFindScope::Document => find_matches(value, query, options),
        TextFindScope::Selection => match find_scope_range(selection) {
            Some(range) => find_matches_in_range(value, query, options, range),
            None => find_matches(value, query, options),
        },
    }
}

fn occurrence_query(value: &str, selection: TextSelection) -> Option<(usize, usize)> {
    let range = selection.ordered();
    if range.start != range.end {
        return Some((range.start, range.end));
    }
    let (start, end) = word_range_at(value, selection.focus);
    (start != end).then_some((start, end))
}

fn is_covered(candidate: &std::ops::Range<usize>, selections: &[TextSelection]) -> bool {
    selections.iter().any(|selection| {
        let span = selection.ordered();
        !span.is_empty() && candidate.start < span.end && span.start < candidate.end
    })
}

fn next_occurrence(
    value: &str,
    selections: &[TextSelection],
    primary: TextSelection,
    previous: bool,
) -> Option<std::ops::Range<usize>> {
    let (query_start, query_end) = occurrence_query(value, primary)?;
    let query = &value[query_start..query_end];
    if query.chars().all(char::is_whitespace) {
        return None;
    }
    let matches = find_matches(
        value,
        query,
        TextSearchOptions {
            whole_word: true,
            ..TextSearchOptions::default()
        },
    );
    if matches.is_empty() {
        return None;
    }
    let last_end = selections
        .iter()
        .map(|selection| selection.ordered().end)
        .max()
        .unwrap_or(0);
    let first_start = selections
        .iter()
        .map(|selection| selection.ordered().start)
        .min()
        .unwrap_or(0);
    let start_index = if previous {
        matches
            .iter()
            .rposition(|found| found.end <= first_start)
            .unwrap_or(matches.len() - 1)
    } else {
        matches
            .iter()
            .position(|found| found.start >= last_end)
            .unwrap_or(0)
    };
    for step in 0..matches.len() {
        let index = if previous {
            (start_index + matches.len() - step) % matches.len()
        } else {
            (start_index + step) % matches.len()
        };
        if !is_covered(&matches[index], selections) {
            return Some(matches[index].clone());
        }
    }
    None
}

/// Collapse every selection onto the primary cursor.
pub fn collapse_focused_text_selections(
    cx: &mut AppContext,
    document: DocumentId,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    let state = cx_editor_state(cx, focused.node)?;
    if !state.has_additional_selections() {
        return Ok(false);
    }
    cx_write_editor_selections(cx, focused.node, state.selection, Vec::new())
}

/// Select `start..end` on the focused text editor, unfolding enclosing folds.
pub fn select_focused_text_range(
    cx: &mut AppContext,
    document: DocumentId,
    start: usize,
    end: usize,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    let state = cx_editor_state(cx, focused.node)?;
    let start = clamp_focus(&state.value, start);
    let end = clamp_focus(&state.value, end);
    cx_set_text_edit_caret_goal_x(cx, None);
    cx_unfold_text_folds_containing(cx, focused.node, &[start, end])?;
    cx_write_editor_selections(cx, focused.node, TextSelection::new(start, end), Vec::new())
}

/// Add one cursor on the visual line above (`above`) or below every active selection.
pub fn add_focused_text_cursor(
    cx: &mut AppContext,
    document: DocumentId,
    above: bool,
    shaper: Option<&mut dyn TextShaper>,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if !focused.multiline || !focused.accepts_selection {
        return Ok(false);
    }
    let state = cx_editor_state(cx, focused.node)?;
    let intent = if above {
        TextCaretIntent::Up
    } else {
        TextCaretIntent::Down
    };
    let value = state.value.clone();
    let selections = state.selections().into_owned();
    let mut candidates: Vec<TextSelection> = Vec::with_capacity(selections.len());
    match (
        shaper,
        world_text_input_shape_context(cx_world(cx), focused.node),
    ) {
        (Some(shaper), Some((style, constraints))) => {
            let probe_text = cx_editor_probe_text(cx, focused.node, None);
            let mut geometry = EditorGeometry {
                shaper,
                node: focused.node,
                text: TextContent { value: probe_text },
                style,
                constraints,
            };
            let mut probe = geometry.probe();
            for &selection in &selections {
                let Some((moved, _)) =
                    vertical_caret_focus(&value, selection, intent, false, None, &mut probe)
                else {
                    continue;
                };
                let (_, source_y, _) = probe(clamp_focus(&value, selection.focus));
                let (_, moved_y, _) = probe(clamp_focus(&value, moved.focus));
                let distinct = if above {
                    moved_y + f32::EPSILON < source_y
                } else {
                    moved_y > source_y + f32::EPSILON
                };
                if distinct {
                    candidates.push(moved);
                }
            }
        }
        _ => {
            for &selection in &selections {
                let Some(moved) = vertical_caret_focus_logical(&value, selection, intent, false)
                else {
                    continue;
                };
                let source_line = logical_line_range(&value, selection.focus).0;
                let moved_line = logical_line_range(&value, moved.focus).0;
                let distinct = if above {
                    moved_line < source_line
                } else {
                    moved_line > source_line
                };
                if distinct {
                    candidates.push(moved);
                }
            }
        }
    }
    if candidates.is_empty() {
        return Ok(false);
    }
    let mut next = state;
    if !next.add_selections(&candidates) {
        return Ok(false);
    }
    cx_write_editor_selections(cx, focused.node, next.selection, next.additional_selections)
}

/// Select the next (`previous = false`) or previous literal occurrence of
/// the primary selection's text (or word at caret).
pub fn select_focused_text_occurrence(
    cx: &mut AppContext,
    document: DocumentId,
    previous: bool,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if !focused.multiline || !focused.accepts_selection {
        return Ok(false);
    }
    let state = cx_editor_state(cx, focused.node)?;
    let Some(found) = next_occurrence(&state.value, &state.selections(), state.selection, previous)
    else {
        return Ok(false);
    };
    let mut next = state;
    if !next.add_selections(&[TextSelection::new(found.start, found.end)]) {
        return Ok(false);
    }
    cx_write_editor_selections(cx, focused.node, next.selection, next.additional_selections)
}

/// Select every literal occurrence of the primary selection's text (or word at caret).
pub fn select_all_focused_text_occurrences(
    cx: &mut AppContext,
    document: DocumentId,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if !focused.multiline || !focused.accepts_selection {
        return Ok(false);
    }
    let state = cx_editor_state(cx, focused.node)?;
    let selections = state.selections().into_owned();
    let Some((query_start, query_end)) = occurrence_query(&state.value, state.selection) else {
        return Ok(false);
    };
    let query = &state.value[query_start..query_end];
    let matches = find_matches(
        &state.value,
        query,
        TextSearchOptions {
            whole_word: true,
            ..TextSearchOptions::default()
        },
    );
    let candidates: Vec<TextSelection> = matches
        .iter()
        .filter(|found| !is_covered(found, &selections))
        .map(|found| TextSelection::new(found.start, found.end))
        .collect();
    if candidates.is_empty() {
        return Ok(false);
    }
    let mut next = state;
    if !next.add_selections(&candidates) {
        return Ok(false);
    }
    cx_write_editor_selections(cx, focused.node, next.selection, next.additional_selections)
}

/// Expand every selection of the focused editor one level.
pub fn expand_focused_text_selection(
    cx: &mut AppContext,
    document: DocumentId,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if !focused.accepts_selection {
        return Ok(false);
    }
    let state = cx_editor_state(cx, focused.node)?;
    let selections = state.selections().into_owned();
    let primary_index = selections
        .iter()
        .position(|selection| *selection == state.selection)
        .unwrap_or(0);
    let mut next_selections = Vec::with_capacity(selections.len());
    let mut grew = false;
    for &selection in &selections {
        let next = expanded_selection(&state.value, selection).unwrap_or(selection);
        grew |= next != selection;
        next_selections.push(next);
    }
    if !grew {
        return Ok(false);
    }
    let entry = (state.selection, state.additional_selections.clone());
    let expansions = cx_text_edit_selection_expansions_mut(cx);
    match expansions {
        Some((node, history, value)) if *node == focused.node && *value == state.value => {
            history.push(entry);
        }
        _ => {
            *expansions = Some((focused.node, vec![entry], state.value.to_string()));
        }
    }
    cx_set_text_edit_caret_goal_x(cx, None);
    let primary = next_selections[primary_index];
    let additional = next_selections
        .into_iter()
        .enumerate()
        .filter(|(index, _)| *index != primary_index)
        .map(|(_, selection)| selection)
        .collect();
    cx_write_editor_selections(cx, focused.node, primary, additional)
}

/// Undo one [`expand_focused_text_selection`] step.
pub fn shrink_focused_text_selection(
    cx: &mut AppContext,
    document: DocumentId,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    let state = cx_editor_state(cx, focused.node)?;
    let expansions = cx_text_edit_selection_expansions_mut(cx);
    match expansions {
        Some((node, history, value))
            if *node == focused.node && **value == state.value && !history.is_empty() =>
        {
            let (primary, additional) = history.pop().expect("non-empty checked above");
            cx_set_text_edit_caret_goal_x(cx, None);
            cx_write_editor_selections(cx, focused.node, primary, additional)
        }
        _ => {
            *expansions = None;
            Ok(false)
        }
    }
}

/// Select the next literal match of `query` in the focused text editor.
pub fn find_next_focused_text_match(
    cx: &mut AppContext,
    document: DocumentId,
    query: &str,
    options: TextSearchOptions,
    scope: TextFindScope,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if !focused.accepts_selection {
        return Ok(false);
    }
    let state = cx_editor_state(cx, focused.node)?;
    let matches = find_matches_in_scope(&state.value, query, options, scope, &state.selection);
    let Some(found) = find_next_match(&matches, state.selection.ordered().end) else {
        return Ok(false);
    };
    cx_set_text_edit_caret_goal_x(cx, None);
    cx_write_editor_selection(cx, focused.node, TextSelection::new(found.start, found.end))
}

/// Select the previous literal match of `query` in the focused text editor.
pub fn find_previous_focused_text_match(
    cx: &mut AppContext,
    document: DocumentId,
    query: &str,
    options: TextSearchOptions,
    scope: TextFindScope,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if !focused.accepts_selection {
        return Ok(false);
    }
    let state = cx_editor_state(cx, focused.node)?;
    let matches = find_matches_in_scope(&state.value, query, options, scope, &state.selection);
    let Some(found) = find_previous_match(&matches, state.selection.ordered().start) else {
        return Ok(false);
    };
    cx_set_text_edit_caret_goal_x(cx, None);
    cx_write_editor_selection(cx, focused.node, TextSelection::new(found.start, found.end))
}

/// Replace the focused editor's primary selection when it matches `query`.
pub fn replace_focused_text_match(
    cx: &mut AppContext,
    document: DocumentId,
    query: &str,
    options: TextSearchOptions,
    replacement: &str,
    preserve_case: bool,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if !focused.accepts_input {
        return Ok(false);
    }
    cx_set_text_edit_caret_goal_x(cx, None);
    cx_edit_editor_multi(
        cx,
        focused.node,
        TextEditOrigin::Structural,
        |value, selection, is_primary| {
            if !is_primary {
                return None;
            }
            let range = selection.ordered();
            let is_match = find_matches(value, query, options).contains(&range);
            if !is_match {
                return None;
            }
            let text = if preserve_case {
                preserve_case_replacement(replacement, &value[range.clone()])
            } else {
                replacement.to_owned()
            };
            let mut next =
                String::with_capacity(value.len() - range.len().min(value.len()) + text.len());
            next.push_str(&value[..range.start]);
            next.push_str(&text);
            next.push_str(&value[range.end..]);
            Some(CursorEdit::Transform {
                next,
                selection: TextSelection::new(range.start, range.start + text.len()),
            })
        },
    )
}

/// Replace every literal match of `query` in the focused editor.
pub fn replace_all_focused_text_matches(
    cx: &mut AppContext,
    document: DocumentId,
    query: &str,
    options: TextSearchOptions,
    replacement: &str,
    scope: TextFindScope,
    preserve_case: bool,
) -> Result<usize, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(0);
    };
    if !focused.accepts_input {
        return Ok(0);
    }
    cx_set_text_edit_caret_goal_x(cx, None);
    let mut replaced = 0usize;
    let applied = cx_edit_editor(cx, focused.node, TextEditOrigin::Structural, |state| {
        let matches = find_matches_in_scope(&state.value, query, options, scope, &state.selection);
        if matches.is_empty() {
            return None;
        }
        let first = matches[0].clone();
        let first_replacement = if preserve_case {
            preserve_case_replacement(replacement, &state.value[first.clone()])
        } else {
            replacement.to_owned()
        };
        let (value, count) = replace_all_matches_in_range(
            &state.value,
            query,
            replacement,
            options,
            match scope {
                TextFindScope::Document => None,
                TextFindScope::Selection => find_scope_range(&state.selection),
            },
            preserve_case,
        );
        replaced = count;
        Some(EditorEdit {
            value,
            selection: TextSelection::new(first.start, first.start + first_replacement.len()),
        })
    })?;
    Ok(if applied { replaced } else { 0 })
}
