//! Code-intelligence overlays: completion popup, hover/diagnostic hover,
//! code folds, and snippet navigation.

use std::any::Any;
use std::sync::Arc;

use nana_ui_core::sort::CompactSort as _;
use nana_ui_runtime::__framework::editor_overlay::TextCompletionViewState;
use nana_ui_runtime::__framework::hooks::CodeEditorOps;
use nana_ui_runtime::__framework::text_editing::{
    CursorEdit, TextReplacement, clamp_boundary, logical_line_range,
};
use nana_ui_runtime::__framework::{
    TextEditorOverlayCmd, TextSnippetSession, cx_commit_mutations, cx_edit_editor_multi,
    cx_editor_state, cx_preserves_hover_card_editor_focus, cx_set_text_edit_caret_goal_x,
    cx_sync_hover_card_focus, cx_world, cx_write_editor_selection, world_diagnostic_hover_ids,
    world_editor_frame, world_hit_test, world_text_completion_hit, world_text_completion_panel_hit,
    world_text_completion_view, world_text_diagnostic_hit, world_text_display_view,
    world_text_fold_view_state, world_text_hover_panel_at, world_text_hover_view,
    world_text_signature_help, world_text_snippet_session,
};
use nana_ui_runtime::{
    AppContext, DocumentId, FrameworkError, MutationQueue, StableNodeId, TextArea, TextCodeFold,
    TextCompletion, TextCompletionAccepted, TextEditOrigin, TextSelection, TextSnippet, UiWorld,
};

use super::caret::editor_point;
use crate::code_editor::{CodeEditor, CodeEditorOverlayCmd};

const TEXT_COMPLETION_VISIBLE_ROWS: usize = 8;

/// Expand a lightweight `$1..$N` / `$0` snippet body at `base`.
fn expand_snippet_body(body: &str, base: usize) -> (String, Vec<usize>, usize) {
    let mut text = String::with_capacity(body.len());
    let mut stops: Vec<(u32, usize)> = Vec::new();
    let mut final_caret: Option<usize> = None;
    let mut characters = body.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '$' && characters.peek().is_some_and(|next| next.is_ascii_digit()) {
            let mut number = characters.next().unwrap().to_digit(10).unwrap_or(0);
            while let Some(next) = characters.peek()
                && next.is_ascii_digit()
            {
                number = number * 10 + next.to_digit(10).unwrap_or(0);
                characters.next();
            }
            let offset = base + text.len();
            if number == 0 {
                final_caret = Some(offset);
            } else {
                stops.push((number, offset));
            }
            continue;
        }
        text.push(character);
    }
    stops.compact_sort_by_key(|(number, _)| *number);
    let caret = final_caret.unwrap_or(base + text.len());
    (
        text,
        stops.into_iter().map(|(_, offset)| offset).collect(),
        caret,
    )
}

/// Word-prefix bytes replaced when accepting a completion candidate.
fn is_word_prefix_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn word_prefix_start(value: &str, caret: usize) -> usize {
    let bytes = value.as_bytes();
    let caret = caret.min(bytes.len());
    let mut start = caret;
    while start > 0 && is_word_prefix_byte(bytes[start - 1]) {
        start -= 1;
    }
    start
}

fn focused_completion_session(
    cx: &AppContext,
    document: DocumentId,
) -> Option<(StableNodeId, TextCompletionViewState)> {
    let focused = cx.focused_text_editor(document)?;
    if !focused.multiline || !focused.accepts_input {
        return None;
    }
    let state = world_text_completion_view(cx_world(cx), focused.node)?;
    (!state.items.is_empty() && !state.dismissed).then_some((focused.node, state))
}

/// Whether the focused multiline editor has an active (non-empty, non-dismissed)
/// completion popup.
pub fn focused_text_completion_active(cx: &AppContext, document: DocumentId) -> bool {
    focused_completion_session(cx, document).is_some()
}

/// Whether the focused editor is showing signature help.
pub fn focused_text_signature_showing(cx: &AppContext, document: DocumentId) -> bool {
    cx.focused_text_editor(document)
        .is_some_and(|focused| world_text_signature_help(cx_world(cx), focused.node).is_some())
}

/// Navigate up/down in the completion popup. Returns `Ok(false)` when inactive
/// or already at the boundary.
pub fn move_focused_text_completion(
    cx: &mut AppContext,
    document: DocumentId,
    down: bool,
) -> Result<bool, FrameworkError> {
    let Some((node, state)) = focused_completion_session(cx, document) else {
        return Ok(false);
    };
    let len = state.items.len();
    let selected = if down {
        (state.selected + 1).min(len - 1)
    } else {
        state.selected.saturating_sub(1)
    };
    let scroll = completion_scroll_follow(selected, state.scroll, len);
    if selected == state.selected && scroll == state.scroll {
        return Ok(false);
    }
    let mut mutations = MutationQueue::new();
    CodeEditor::set_completion_view(&mut mutations, node, selected, scroll);
    cx_commit_mutations(cx, mutations)?;
    Ok(true)
}

/// Accept a completion candidate (at `row`, or the currently selected row).
pub fn accept_focused_text_completion(
    cx: &mut AppContext,
    document: DocumentId,
    row: Option<usize>,
) -> Result<bool, FrameworkError> {
    let Some((_, state)) = focused_completion_session(cx, document) else {
        return Ok(false);
    };
    let index = row.unwrap_or(state.selected);
    let Some(item) = state.items.get(index).cloned() else {
        return Ok(false);
    };
    let label = item.label.clone();
    let focused = cx
        .focused_text_editor(document)
        .expect("session implies editor");
    cx_set_text_edit_caret_goal_x(cx, None);
    if let Some(session) = world_text_snippet_session(cx_world(cx), focused.node)
        && let Some(group) = session
            .index
            .checked_sub(1)
            .and_then(|i| session.placeholders.get(i))
        && group.choices.iter().any(|choice| choice == &label)
        && let Some(range) = group.ranges.first()
    {
        let mut next = cx_editor_state(cx, focused.node)?;
        next.selection = TextSelection::new(range.start, range.end);
        next.replace_primary_selection(&label);
        let changed = nana_ui_runtime::__framework::cx_commit_editor_value(
            cx,
            focused.node,
            next.value,
            next.selection,
            Vec::new(),
            TextEditOrigin::Structural,
        )?;
        dismiss_focused_text_completion(cx, document)?;
        emit_text_completion_accepted(cx, focused.node, index, item)?;
        return Ok(changed);
    }
    if let Some(raw_edit) = &item.edit {
        let mut edit = raw_edit.clone();
        let expansion = if let Some(body) = &edit.snippet {
            let variables = crate::snippet::context_variables(
                &edit.source,
                TextSelection::caret(edit.caret),
                &edit.variables,
            );
            let Some(expansion) = crate::expand_text_snippet_with_variables(body, &variables)
            else {
                return Ok(false);
            };
            edit.text = expansion.text.clone();
            edit.stops = expansion
                .placeholders
                .iter()
                .map(|g| g.ranges[0].clone())
                .collect();
            Some(expansion)
        } else {
            None
        };
        let current = cx_editor_state(cx, focused.node)?;
        if current.value != edit.source.as_ref()
            || current.selection != TextSelection::caret(edit.caret)
        {
            return Ok(false);
        }
        let mut replacements = edit.additional.clone();
        replacements.push((edit.range.clone(), edit.text.clone()));
        replacements.compact_sort_by_key(|(range, _)| (range.start, range.end));
        if replacements.iter().any(|(range, _)| {
            range.start > range.end
                || range.end > current.value.len()
                || !current.value.is_char_boundary(range.start)
                || !current.value.is_char_boundary(range.end)
        }) || replacements
            .windows(2)
            .any(|pair| pair[0].0.end > pair[1].0.start || pair[0].0.start == pair[1].0.start)
            || edit.stops.iter().any(|stop| {
                stop.start > stop.end
                    || !edit.text.is_char_boundary(stop.start)
                    || !edit.text.is_char_boundary(stop.end)
            })
        {
            return Ok(false);
        }
        let shift: isize = edit
            .additional
            .iter()
            .filter(|(range, _)| range.end <= edit.range.start)
            .map(|(range, text)| text.len() as isize - range.len() as isize)
            .sum();
        let base = edit
            .range
            .start
            .checked_add_signed(shift)
            .expect("validated disjoint edits");
        let mut next = current;
        for (range, text) in replacements.into_iter().rev() {
            next.selection = TextSelection::new(range.start, range.end);
            next.replace_primary_selection(&text);
        }
        next.selection = edit
            .stops
            .first()
            .map(|stop| TextSelection::new(base + stop.start, base + stop.end))
            .unwrap_or_else(|| TextSelection::caret(base + edit.text.len()));
        let changed = nana_ui_runtime::__framework::cx_commit_editor_value(
            cx,
            focused.node,
            next.value,
            next.selection,
            next.additional_selections,
            TextEditOrigin::Structural,
        )?;
        if changed {
            let stops = edit
                .stops
                .iter()
                .map(|range| base + range.start)
                .collect::<Vec<_>>();
            let selection_ends = edit.stops.iter().map(|range| base + range.end).collect();
            let session = (!stops.is_empty()
                && expansion.as_ref().is_none_or(|e| e.placeholders.len() > 1))
            .then_some(TextSnippetSession {
                exit_on_last: true,
                stops,
                selection_ends,
                placeholders: expansion
                    .map(|e| {
                        e.placeholders
                            .into_iter()
                            .map(|mut g| {
                                for r in &mut g.ranges {
                                    r.start += base;
                                    r.end += base;
                                }
                                for (r, _) in &mut g.transforms {
                                    r.start += base;
                                    r.end += base;
                                }
                                g
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                index: 1,
            });
            let mut mutations = MutationQueue::new();
            CodeEditor::set_snippet(&mut mutations, focused.node, session);
            cx_commit_mutations(cx, mutations)?;
        }
        emit_text_completion_accepted(cx, focused.node, index, item)?;
        return Ok(changed);
    }
    let changed = cx_edit_editor_multi(
        cx,
        focused.node,
        TextEditOrigin::Structural,
        |value, selection, is_primary| {
            if !is_primary {
                return None;
            }
            let caret = clamp_boundary(value, selection.focus);
            let start = word_prefix_start(value, caret);
            Some(CursorEdit::Span(TextReplacement {
                range: start..caret,
                insert: label.clone(),
                caret: start + label.len(),
            }))
        },
    )?;
    emit_text_completion_accepted(cx, focused.node, index, item)?;
    Ok(changed)
}

fn emit_text_completion_accepted(
    cx: &mut AppContext,
    node: StableNodeId,
    index: usize,
    item: TextCompletion,
) -> Result<(), FrameworkError> {
    let Some(entity) = cx.view_entity::<TextArea>(node) else {
        return Ok(());
    };
    cx.update_component(entity, |_, vcx| {
        vcx.emit(TextCompletionAccepted { index, item });
    })
}

/// Dismiss the completion popup on Escape while retaining its items.
pub fn dismiss_focused_text_completion(
    cx: &mut AppContext,
    document: DocumentId,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    let Some(state) = world_text_completion_view(cx_world(cx), focused.node) else {
        return Ok(false);
    };
    if state.dismissed {
        return Ok(false);
    }
    let mut mutations = MutationQueue::new();
    CodeEditor::set_completion_dismissed(&mut mutations, focused.node);
    cx_commit_mutations(cx, mutations)?;
    Ok(true)
}

/// Reopen a dismissed completion popup.
pub fn reopen_focused_text_completion(
    cx: &mut AppContext,
    document: DocumentId,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    let Some(state) = world_text_completion_view(cx_world(cx), focused.node) else {
        return Ok(false);
    };
    if !state.dismissed {
        return Ok(false);
    }
    let mut mutations = MutationQueue::new();
    CodeEditor::set_completion_reopened(&mut mutations, focused.node);
    cx_commit_mutations(cx, mutations)?;
    Ok(true)
}

/// Scroll the completion popup by `rows`.
pub fn scroll_focused_text_completion(
    cx: &mut AppContext,
    document: DocumentId,
    rows: isize,
) -> Result<bool, FrameworkError> {
    let Some((node, state)) = focused_completion_session(cx, document) else {
        return Ok(false);
    };
    let len = state.items.len();
    let scroll = clamp_scroll(state.scroll as isize + rows, len);
    if scroll == state.scroll {
        return Ok(true);
    }
    let mut mutations = MutationQueue::new();
    CodeEditor::set_completion_view(&mut mutations, node, state.selected, scroll);
    cx_commit_mutations(cx, mutations)?;
    Ok(true)
}

/// Query which completion row sits at `(x, y)`.
pub fn completion_hit_at(
    cx: &AppContext,
    document: DocumentId,
    x: f32,
    y: f32,
) -> Result<Option<usize>, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(None);
    };
    if !focused.multiline {
        return Ok(None);
    }
    Ok(world_text_completion_hit(cx_world(cx), focused.node, x, y))
}

/// Route a wheel scroll at `(x, y)` to an anchored completion or hover popup.
pub fn scroll_text_overlay_at(
    cx: &mut AppContext,
    document: DocumentId,
    x: f32,
    y: f32,
    rows: isize,
) -> Result<bool, FrameworkError> {
    if let Some(focused) = cx.focused_text_editor(document)
        && world_text_completion_panel_hit(cx_world(cx), focused.node, x, y)
    {
        return scroll_focused_text_completion(cx, document, rows);
    }
    let Some(node) = world_text_hover_panel_at(cx_world(cx), document, x, y) else {
        return Ok(false);
    };
    let Some(state) = world_text_hover_view(cx_world(cx), node) else {
        return Ok(false);
    };
    let line_count = state.doc.body.lines().count();
    let scroll = clamp_scroll(state.scroll as isize + rows, line_count);
    if scroll == state.scroll {
        return Ok(true);
    }
    let mut mutations = MutationQueue::new();
    CodeEditor::set_hover_scroll(&mut mutations, node, scroll);
    cx_commit_mutations(cx, mutations)?;
    Ok(true)
}

/// Update diagnostic hover popup at `(x, y)`.
pub fn update_text_diagnostic_hover(
    cx: &mut AppContext,
    document: DocumentId,
    x: f32,
    y: f32,
) -> Result<(), FrameworkError> {
    if diagnostic_hover_panel_holds(cx, document, x, y) {
        return Ok(());
    }
    let target = world_hit_test(cx_world(cx), document, x, y);
    update_text_diagnostic_hover_hit(cx, document, x, y, target)
}

fn diagnostic_hover_panel_holds(cx: &AppContext, document: DocumentId, x: f32, y: f32) -> bool {
    world_text_hover_panel_at(cx_world(cx), document, x, y).is_some_and(|node| {
        world_text_hover_view(cx_world(cx), node).is_some_and(|state| state.diagnostic)
    })
}

/// [`update_text_diagnostic_hover`] with hit-test `target` already resolved.
pub fn update_text_diagnostic_hover_hit(
    cx: &mut AppContext,
    document: DocumentId,
    x: f32,
    y: f32,
    target: Option<StableNodeId>,
) -> Result<(), FrameworkError> {
    if diagnostic_hover_panel_holds(cx, document, x, y) {
        return Ok(());
    }
    if target.is_none_or(|id| world_editor_frame(cx_world(cx), id).is_none())
        && world_diagnostic_hover_ids(cx_world(cx)).is_empty()
    {
        return Ok(());
    }
    let hit = target.and_then(|id| {
        let (x, y) = editor_point(cx, id, x, y);
        let (local_x, local_y) = world_editor_frame(cx_world(cx), id)?.text_point(x, y);
        world_text_diagnostic_hit(cx_world(cx), id, local_x, local_y).map(|hover| (id, hover))
    });
    let mut mutations = MutationQueue::new();
    let mut dirty = false;
    if let Some((id, hover)) = hit.as_ref() {
        CodeEditor::set_diagnostic_hover(&mut mutations, *id, Some(hover.clone()));
        dirty = true;
    }
    for id in world_diagnostic_hover_ids(cx_world(cx)) {
        if hit.as_ref().is_some_and(|(hit_id, _)| *hit_id == id) {
            continue;
        }
        CodeEditor::set_diagnostic_hover(&mut mutations, id, None);
        dirty = true;
    }
    if dirty {
        cx_commit_mutations(cx, mutations)?;
    }
    Ok(())
}

fn completion_scroll_follow(selected: usize, scroll: usize, len: usize) -> usize {
    let visible = TEXT_COMPLETION_VISIBLE_ROWS.min(len);
    if selected < scroll {
        selected
    } else if selected >= scroll + visible {
        selected + 1 - visible
    } else {
        scroll
    }
}

fn clamp_scroll(scroll: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    scroll.clamp(0, (len - 1) as isize) as usize
}

/// Unfold any code folds hiding any byte offset in `offsets`.
pub fn unfold_text_folds_containing(
    cx: &mut AppContext,
    node: StableNodeId,
    offsets: &[usize],
) -> Result<(), FrameworkError> {
    let Some(view) = world_text_display_view(cx_world(cx), node) else {
        return Ok(());
    };
    let to_unfold: Vec<TextCodeFold> = view
        .spans
        .iter()
        .filter(|span| offsets.iter().any(|offset| view.span_hides(span, *offset)))
        .filter_map(|span| match &span.kind {
            nana_ui_runtime::__framework::TextDisplaySpanKind::Fold { fold, .. } => Some(*fold),
            nana_ui_runtime::__framework::TextDisplaySpanKind::Inlay => None,
        })
        .collect();
    if to_unfold.is_empty() {
        return Ok(());
    }
    let mut state = world_text_fold_view_state(cx_world(cx), node).unwrap_or_default();
    state.collapsed.retain(|fold| !to_unfold.contains(fold));
    let mut mutations = MutationQueue::new();
    CodeEditor::set_fold_collapsed(&mut mutations, node, state.collapsed.into());
    cx_commit_mutations(cx, mutations)?;
    Ok(())
}

/// Update one fold's collapsed flag on `node`.
pub fn set_node_text_fold(
    cx: &mut AppContext,
    node: StableNodeId,
    fold: TextCodeFold,
    collapse: bool,
) -> Result<bool, FrameworkError> {
    let mut state = world_text_fold_view_state(cx_world(cx), node).unwrap_or_default();
    let changed = if collapse {
        if state.collapsed.contains(&fold) {
            false
        } else {
            state.collapsed.push(fold);
            state
                .collapsed
                .compact_sort_by_key(|fold| (fold.start, fold.end));
            true
        }
    } else {
        let before = state.collapsed.len();
        state.collapsed.retain(|entry| *entry != fold);
        state.collapsed.len() != before
    };
    if !changed {
        return Ok(false);
    }
    let mut mutations = MutationQueue::new();
    CodeEditor::set_fold_collapsed(&mut mutations, node, state.collapsed.into());
    cx_commit_mutations(cx, mutations)?;
    Ok(true)
}

/// Toggle the innermost fold enclosing `offset` (or the primary caret).
pub fn toggle_focused_text_fold(
    cx: &mut AppContext,
    document: DocumentId,
    offset: Option<usize>,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if !focused.multiline || !focused.accepts_selection {
        return Ok(false);
    }
    let state = cx_editor_state(cx, focused.node)?;
    let view = world_text_fold_view_state(cx_world(cx), focused.node);
    let offered = view.as_ref().map_or(&[][..], |state| &state.offered);
    let at = offset.unwrap_or(state.selection.focus);
    let at = clamp_boundary(&state.value, at);
    let fold = offered
        .iter()
        .filter(|fold| {
            let line_start = logical_line_range(&state.value, fold.start).0;
            line_start <= at && at <= fold.end
        })
        .max_by_key(|fold| fold.start)
        .copied();
    let Some(fold) = fold else {
        return Ok(false);
    };
    let collapsed = view.is_some_and(|state| state.collapsed.contains(&fold));
    set_node_text_fold(cx, focused.node, fold, !collapsed)
}

/// Unfold every collapsed fold in the focused editor.
pub fn unfold_all_focused_text_folds(
    cx: &mut AppContext,
    document: DocumentId,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    let Some(state) = world_text_fold_view_state(cx_world(cx), focused.node) else {
        return Ok(false);
    };
    if state.collapsed.is_empty() {
        return Ok(false);
    }
    let mut mutations = MutationQueue::new();
    CodeEditor::set_fold_collapsed(&mut mutations, focused.node, Arc::from([]));
    cx_commit_mutations(cx, mutations)?;
    Ok(true)
}

/// Query currently collapsed folds of the focused editor.
pub fn focused_text_collapsed_folds(cx: &AppContext, document: DocumentId) -> Vec<TextCodeFold> {
    cx.focused_text_editor(document)
        .and_then(|focused| world_text_fold_view_state(cx_world(cx), focused.node))
        .map(|state| state.collapsed)
        .unwrap_or_default()
}

/// Insert a snippet at the focused multiline editor's primary selection.
pub fn insert_focused_text_snippet(
    cx: &mut AppContext,
    document: DocumentId,
    snippet: &TextSnippet,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if !focused.multiline || !focused.accepts_input {
        return Ok(false);
    }
    let node = focused.node;
    cx_set_text_edit_caret_goal_x(cx, None);
    let state = cx_editor_state(cx, node)?;
    let (insert, stops, final_caret) =
        expand_snippet_body(&snippet.body, state.selection.ordered().start);
    let mut next = state.clone();
    if !next.replace_primary_selection(&insert) {
        return Ok(false);
    }
    let session = (!stops.is_empty()).then_some(TextSnippetSession {
        exit_on_last: false,
        stops,
        selection_ends: Vec::new(),
        placeholders: Vec::new(),
        index: 0,
    });
    next.selection = TextSelection::caret(final_caret);
    let previous = world_text_snippet_session(cx_world(cx), node);
    if previous.is_some() {
        let mut mutations = MutationQueue::new();
        CodeEditor::set_snippet(&mut mutations, node, None);
        cx_commit_mutations(cx, mutations)?;
    }
    if !nana_ui_runtime::__framework::cx_commit_editor_value(
        cx,
        node,
        next.value,
        next.selection,
        next.additional_selections,
        TextEditOrigin::Structural,
    )? {
        if previous.is_some() {
            let mut mutations = MutationQueue::new();
            CodeEditor::set_snippet(&mut mutations, node, previous);
            cx_commit_mutations(cx, mutations)?;
        }
        return Ok(false);
    }
    let mut mutations = MutationQueue::new();
    CodeEditor::set_snippet(&mut mutations, node, session);
    cx_commit_mutations(cx, mutations)?;
    Ok(true)
}

/// Step forward/backward through snippet placeholder stops.
pub fn advance_focused_text_snippet(
    cx: &mut AppContext,
    document: DocumentId,
    reverse: bool,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if !focused.multiline || !focused.accepts_selection {
        return Ok(false);
    }
    let node = focused.node;
    let session = world_text_snippet_session(cx_world(cx), node);
    let Some(mut session) = session else {
        return Ok(false);
    };
    let mut ended = false;
    let caret = if reverse {
        if session.index <= 1 {
            ended = true;
            None
        } else {
            session.index -= 2;
            let caret = session.stops[session.index];
            session.index += 1;
            Some(caret)
        }
    } else if session.index >= session.stops.len() {
        ended = true;
        None
    } else {
        let caret = session.stops[session.index];
        session.index += 1;
        Some(caret)
    };
    if let Some(caret) = caret {
        let state = cx_editor_state(cx, node)?;
        if clamp_boundary(&state.value, caret) != caret {
            ended = true;
        } else {
            let end = session
                .selection_ends
                .get(session.index.saturating_sub(1))
                .copied()
                .unwrap_or(caret);
            cx_write_editor_selection(cx, node, TextSelection::new(caret, end))?;
        }
    }
    if session.exit_on_last && session.index == session.stops.len() {
        ended = true;
    }
    let session = (!ended).then_some(session);
    let mut mutations = MutationQueue::new();
    CodeEditor::set_snippet(&mut mutations, node, session);
    cx_commit_mutations(cx, mutations)?;
    Ok(true)
}

/// End any active snippet session on the focused editor (Esc).
pub fn cancel_focused_text_snippet(
    cx: &mut AppContext,
    document: DocumentId,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if world_text_snippet_session(cx_world(cx), focused.node).is_none() {
        return Ok(false);
    }
    let mut mutations = MutationQueue::new();
    CodeEditor::set_snippet(&mut mutations, focused.node, None);
    cx_commit_mutations(cx, mutations)?;
    Ok(true)
}

/// Capture an active snippet session from `world` for `CodeEditorOps::prepare_snippet_edit`.
pub fn prepare_snippet_edit(world: &UiWorld, node: StableNodeId) -> Option<Box<dyn Any + Send>> {
    world_text_snippet_session(world, node).map(|session| Box::new(session) as Box<dyn Any + Send>)
}

/// Advance linked snippet placeholders after an edit (`CodeEditorOps::apply_snippet_edit`).
pub fn apply_snippet_edit(
    raw: Box<dyn Any + Send>,
    old: &str,
    new: &str,
    selection: TextSelection,
) -> Option<(String, TextSelection, Box<dyn TextEditorOverlayCmd>)> {
    let session = raw.downcast::<TextSnippetSession>().ok()?;
    let (value, selection, next) = crate::snippet::linked_edit(&session, old, new, selection)?;
    Some((
        value,
        selection,
        Box::new(CodeEditorOverlayCmd::SetSnippet {
            session: Some(Box::new(next)),
        }),
    ))
}

pub(crate) static CODE_EDITOR_OPS: CodeEditorOps = CodeEditorOps {
    update_diagnostic_hover_hit: CodeEditor::update_diagnostic_hover_hit,
    preserves_hover_card_editor_focus: cx_preserves_hover_card_editor_focus,
    cancel_focused_selection_drag: CodeEditor::cancel_selection_drag,
    cancel_focused_snippet: CodeEditor::cancel_snippet,
    focused_signature_showing: CodeEditor::signature_showing,
    dismiss_focused_completion: CodeEditor::dismiss_completion,
    collapse_focused_selections: CodeEditor::collapse_selections,
    advance_focused_snippet: CodeEditor::advance_snippet,
    focused_completion_active: CodeEditor::completion_active,
    move_focused_completion: |cx, doc, down| CodeEditor::move_completion(cx, doc, down).map(|_| ()),
    accept_focused_completion: CodeEditor::accept_completion,
    toggle_comment: CodeEditor::toggle_comment,
    indent: CodeEditor::indent,
    code_edit_typed: CodeEditor::typed,
    sync_hover_card_focus: cx_sync_hover_card_focus,
    scroll_text_overlay_at: CodeEditor::scroll_overlay_at,
    set_node_text_fold,
    unfold_text_folds_containing,
    add_focused_text_cursor: CodeEditor::add_cursor,
    duplicate_focused_text_lines: CodeEditor::duplicate_lines,
    move_focused_text_lines: CodeEditor::move_lines,
    select_focused_text_occurrence: CodeEditor::select_occurrence,
    delete_focused_text_lines: CodeEditor::delete_lines,
    join_focused_text_lines: CodeEditor::join_lines,
    transform_focused_text_case: CodeEditor::transform_case,
    prepare_snippet_edit,
    apply_snippet_edit,
};
