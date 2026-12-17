//! Code-editor line-editing, auto-pair/comment/indent, bracket jump,
//! minimap navigation, atom close, and selection-drag cancel helpers.

use std::sync::Arc;

use nana_ui_runtime::__framework::text_editing::{
    CursorEdit, TextLineDirection, atoms_in, auto_pair_edit, clamp_boundary, delete_lines,
    duplicate_lines, indent_selection, join_lines, matching_bracket_pair, move_lines,
    moved_selection, outdent_selection, sort_lines, toggle_line_comment, transform_selection_case,
};
use nana_ui_runtime::__framework::{
    TextEditorKind, cx_clear_wheel_scroll, cx_commit_mutations, cx_edit_editor_multi,
    cx_editor_state, cx_editor_text_atoms, cx_set_text_drop_indicator,
    cx_set_text_edit_caret_goal_x, cx_set_text_edit_minimap_drag, cx_set_text_viewport_pin,
    cx_take_text_edit_selection_drag, cx_text_edit_selection_drag, cx_world,
    cx_write_editor_selection, world_pointer_layout_position, world_scroll_request,
};
use nana_ui_runtime::{
    AppContext, ComputedStyle, DocumentId, Entity, FrameworkError, MutationQueue, ScrollOffset,
    StableNodeId, TextArea, TextAtomClosed, TextContent, TextDeleteKind, TextEditOrigin,
    TextSelection, TextShapeConstraints, TextShaper,
};

/// A [`TextShaper`] probe bound to one editor node's shaped layout.
pub(super) struct EditorGeometry<'a> {
    pub(super) shaper: &'a mut dyn TextShaper,
    pub(super) node: StableNodeId,
    pub(super) text: TextContent,
    pub(super) style: ComputedStyle,
    pub(super) constraints: TextShapeConstraints,
}

impl EditorGeometry<'_> {
    pub(super) fn probe(&mut self) -> impl FnMut(usize) -> (f32, f32, f32) + '_ {
        move |offset: usize| {
            self.shaper
                .text_position(self.node, &self.text, offset, &self.style, self.constraints)
        }
    }
}

/// Nearest char boundary at or below `offset` (clamped to the value length).
pub(super) fn clamp_focus(value: &str, offset: usize) -> usize {
    clamp_boundary(value, offset)
}

/// A window point in `node`'s layout space: through the scroll offsets
/// and transforms above it, as hit testing sees it.
pub(super) fn editor_point(cx: &AppContext, node: StableNodeId, x: f32, y: f32) -> (f32, f32) {
    world_pointer_layout_position(cx_world(cx), node, x, y).unwrap_or((x, y))
}

/// Apply code-editor auto-pairing for a typed character. `Ok(false)`
/// means the character was not consumed and should type normally.
pub fn code_edit_typed(
    cx: &mut AppContext,
    document: DocumentId,
    typed: char,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if focused.code_editing.is_none() || !focused.accepts_input {
        return Ok(false);
    }
    cx_set_text_edit_caret_goal_x(cx, None);
    cx_edit_editor_multi(
        cx,
        focused.node,
        TextEditOrigin::Typing,
        |value, selection, _| auto_pair_edit(value, selection, typed).map(CursorEdit::Span),
    )
}

/// Indent (`Tab`) or outdent (`Shift+Tab`) the focused code editor.
pub fn code_edit_indent(
    cx: &mut AppContext,
    document: DocumentId,
    outdent: bool,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    let Some(code) = focused.code_editing else {
        return Ok(false);
    };
    if !focused.accepts_input {
        return Ok(false);
    }
    cx_set_text_edit_caret_goal_x(cx, None);
    let unit = code.indent_unit.to_string();
    cx_edit_editor_multi(
        cx,
        focused.node,
        TextEditOrigin::Structural,
        |value, selection, _| {
            let (next, selection) = if outdent {
                outdent_selection(value, selection, &unit)?
            } else {
                indent_selection(value, selection, &unit)?
            };
            Some(CursorEdit::Transform { next, selection })
        },
    )
}

/// Toggle line comments across the selections of the focused code editor.
pub fn code_edit_toggle_comment(
    cx: &mut AppContext,
    document: DocumentId,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    let Some(code) = focused.code_editing else {
        return Ok(false);
    };
    if !focused.accepts_input {
        return Ok(false);
    }
    cx_set_text_edit_caret_goal_x(cx, None);
    let prefix = code.comment_prefix.to_string();
    cx_edit_editor_multi(
        cx,
        focused.node,
        TextEditOrigin::Structural,
        |value, selection, _| {
            let (next, selection) = toggle_line_comment(value, selection, &prefix)?;
            Some(CursorEdit::Transform { next, selection })
        },
    )
}

/// Move the block of lines each selection touches up or down one line,
/// with each selection following its moved text. `Ok(false)` means there
/// is no focused multiline editor or no block can move.
pub fn move_focused_text_lines(
    cx: &mut AppContext,
    document: DocumentId,
    direction: TextLineDirection,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if !focused.multiline || !focused.accepts_input {
        return Ok(false);
    }
    cx_set_text_edit_caret_goal_x(cx, None);
    cx_edit_editor_multi(
        cx,
        focused.node,
        TextEditOrigin::Structural,
        |value, selection, _| {
            let (next, selection) = move_lines(value, selection, direction)?;
            Some(CursorEdit::Transform { next, selection })
        },
    )
}

/// Duplicate the block of lines each selection touches on the line below
/// and select each copy.
pub fn duplicate_focused_text_lines(
    cx: &mut AppContext,
    document: DocumentId,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if !focused.multiline || !focused.accepts_input {
        return Ok(false);
    }
    cx_set_text_edit_caret_goal_x(cx, None);
    cx_edit_editor_multi(
        cx,
        focused.node,
        TextEditOrigin::Structural,
        |value, selection, _| {
            let (next, selection) = duplicate_lines(value, selection)?;
            Some(CursorEdit::Transform { next, selection })
        },
    )
}

/// Delete the block of lines each selection touches, including one
/// adjacent newline.
pub fn delete_focused_text_lines(
    cx: &mut AppContext,
    document: DocumentId,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if !focused.multiline || !focused.accepts_input {
        return Ok(false);
    }
    cx_set_text_edit_caret_goal_x(cx, None);
    cx_edit_editor_multi(
        cx,
        focused.node,
        TextEditOrigin::Delete,
        |value, selection, _| {
            let (next, selection) = delete_lines(value, selection)?;
            Some(CursorEdit::Transform { next, selection })
        },
    )
}

/// Join the lines each selection touches into one line (single-space
/// seams, following lines' indentation removed).
pub fn join_focused_text_lines(
    cx: &mut AppContext,
    document: DocumentId,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if !focused.multiline || !focused.accepts_input {
        return Ok(false);
    }
    cx_set_text_edit_caret_goal_x(cx, None);
    cx_edit_editor_multi(
        cx,
        focused.node,
        TextEditOrigin::Structural,
        |value, selection, _| {
            let (next, selection) = join_lines(value, selection)?;
            Some(CursorEdit::Transform { next, selection })
        },
    )
}

/// Uppercase (`upper`) or lowercase every selection of the focused editor.
pub fn transform_focused_text_case(
    cx: &mut AppContext,
    document: DocumentId,
    upper: bool,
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
        |value, selection, _| {
            let (next, selection) = transform_selection_case(value, selection, upper)?;
            Some(CursorEdit::Transform { next, selection })
        },
    )
}

/// Sort the lines each selection touches by byte order, optionally
/// descending and dropping repeated rows.
pub fn sort_focused_text_lines(
    cx: &mut AppContext,
    document: DocumentId,
    descending: bool,
    unique: bool,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if !focused.multiline || !focused.accepts_input {
        return Ok(false);
    }
    cx_set_text_edit_caret_goal_x(cx, None);
    cx_edit_editor_multi(
        cx,
        focused.node,
        TextEditOrigin::Structural,
        |value, selection, _| {
            let (next, selection) = sort_lines(value, selection, descending, unique)?;
            Some(CursorEdit::Transform { next, selection })
        },
    )
}

/// Move the caret of the focused editor onto the bracket matching the
/// one adjacent to the caret (`()[]{}`, nesting-aware).
pub fn goto_focused_text_matching_bracket(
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
    let Some((open, close)) = matching_bracket_pair(&state.value, state.selection.focus) else {
        return Ok(false);
    };
    let target = if state.selection.focus <= open {
        close
    } else {
        open
    };
    cx_set_text_edit_caret_goal_x(cx, None);
    cx_write_editor_selection(
        cx,
        focused.node,
        moved_selection(state.selection, target, false),
    )
}

/// Minimap navigation: write target scroll to world & component and pin viewport.
pub fn text_editor_minimap_navigate(
    cx: &mut AppContext,
    node: StableNodeId,
    kind: TextEditorKind,
    pointer_id: u64,
    target: ScrollOffset,
) -> Result<bool, FrameworkError> {
    cx_clear_wheel_scroll(cx, node);
    let mut mutations = MutationQueue::new();
    mutations.set_scroll_offset(node, target);
    cx_commit_mutations(cx, mutations)?;
    let applied = world_scroll_request(cx_world(cx), node).unwrap_or(target);
    cx_set_text_viewport_pin(cx, node, Some(applied));
    if kind == TextEditorKind::Area {
        cx.update_component(Entity::<TextArea>::from_stable_id(node), |area, _| {
            area.scroll_offset = applied;
            false
        })?;
    }
    cx_set_text_edit_minimap_drag(cx, Some((pointer_id, node, kind)));
    Ok(true)
}

/// Cancel a live text selection drag (Esc).
pub fn cancel_focused_text_selection_drag(cx: &mut AppContext, document: DocumentId) -> bool {
    let Some(drag) = cx_text_edit_selection_drag(cx) else {
        return false;
    };
    let node = drag.node;
    let owns = cx
        .focused_text_editor(document)
        .is_some_and(|focused| focused.node == node);
    if let Some(drag) = cx_take_text_edit_selection_drag(cx) {
        cx_set_text_drop_indicator(cx, drag.node, None);
    }
    owns
}

/// Delete the atom identified by `token` through the normal editor history
/// and notify [`TextAtomClosed`].
pub fn close_focused_text_atom(
    cx: &mut AppContext,
    document: DocumentId,
    token: &str,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.focused_text_editor(document) else {
        return Ok(false);
    };
    if focused.kind != TextEditorKind::Area || !focused.accepts_input {
        return Ok(false);
    }
    let state = cx_editor_state(cx, focused.node)?;
    let node_atoms = cx_editor_text_atoms(cx, focused.node, focused.kind);
    let atoms = atoms_in(&state.value, &node_atoms);
    let Some(atom) = atoms
        .iter()
        .find(|atom| atom.token.as_ref() == token)
        .cloned()
    else {
        return Ok(false);
    };
    cx_write_editor_selection(cx, focused.node, TextSelection::new(atom.start, atom.end))?;
    if !cx.delete_focused_text(document, TextDeleteKind::Backward)? {
        return Ok(false);
    }
    let entity = Entity::<TextArea>::from_stable_id(focused.node);
    cx.update_component(entity, |_, vcx| {
        vcx.emit(TextAtomClosed {
            token: Arc::clone(&atom.token),
            start: atom.start,
            end: atom.end,
        });
        false
    })?;
    Ok(true)
}
