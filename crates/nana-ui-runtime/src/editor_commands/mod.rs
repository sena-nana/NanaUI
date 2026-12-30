//! Editing commands of a multiline editor: overlays, folds, completions,
//! snippets, line editing, occurrences, find and replace.
//!
//! `nana-ui-code-editor` is the public home of [`CodeEditor`] and re-exports
//! all of this. The code sits beside [`crate::TextArea`] because the editor
//! brings it: `TextArea`'s behavior installs [`CODE_EDITOR_OPS`] with its first
//! node, so a program that creates no `TextArea` links none of it.

pub mod caret;
pub mod code_intel;
pub mod find;
pub mod snippet;

pub(crate) use code_intel::CODE_EDITOR_OPS;

use std::sync::Arc;

use crate::components::TextSnippetSession;
use crate::editor_overlay::{TextCompletionViewState, TextFoldViewState, TextHoverViewState};
use crate::framework::TextEditorKind;
use crate::mutation::TextEditorOverlayCmd;
use crate::schedule::DirtyMask;
use crate::text_editing::{TextLineDirection, TextSearchOptions};
use crate::world::normalize_text_inlays;
use crate::{
    AppContext, DocumentId, FrameworkError, MutationQueue, ScrollOffset, StableNodeId,
    TextFindScope, TextInputVisual, TextShaper, UiWorld,
};
use nana_ui_core::sort::CompactSort as _;

pub use crate::components::TextSnippetSession as SnippetSession;

pub use crate::{
    CodeEditing, LineLabel, TextAtomChip, TextAtomClosed, TextAtomSpan, TextCodeFold,
    TextColorSwatchSpan, TextCompletion, TextCompletionAccepted, TextCompletionEdit,
    TextCompletionPopup, TextCompletionRow, TextCompletionSnapshot, TextDiagnosticSeverity,
    TextDiagnosticSpan, TextFind, TextFoldGeometry, TextFoldGutter, TextGitGutterGeometry,
    TextGitMark, TextGitMarkKind, TextHover, TextHoverPopup, TextInlay, TextMatchMarker,
    TextMatchSpan, TextMatchesFound, TextMinimapGeometry, TextSignatureHelp, TextSignaturePopup,
    TextSnippet, TextStickyLineGeometry, TextWhitespaceKind,
};

/// Typed IDE/LSP overlay mutation command carried inside
/// [`crate::UiMutation::UpdateTextEditorOverlay`].
#[derive(Debug, Clone, PartialEq)]
pub enum CodeEditorOverlayCmd {
    /// Replace the collapsed code-fold set of one editor (view state; committed value untouched).
    SetFoldCollapsed { folds: Arc<[TextCodeFold]> },
    /// Feed or clear (`[]`) inline inlay hints.
    SetInlays { inlays: Arc<[TextInlay]> },
    /// Start, replace, or end (`None`) the snippet session of one editor.
    SetSnippet {
        session: Option<Box<TextSnippetSession>>,
    },
    /// Feed completion candidates; empty list closes popup.
    SetCompletions { items: Arc<[TextCompletion]> },
    /// Update completion popup keyboard selection and scroll offset.
    SetCompletionView { selected: usize, scroll: usize },
    /// Dismiss the completion popup on Escape without discarding the item list.
    SetCompletionDismissed,
    /// Reopen a dismissed completion popup.
    SetCompletionReopened,
    /// Feed or clear (`None`) symbol hover documentation popup.
    SetHover { hover: Option<Box<TextHover>> },
    /// Feed or clear (`None`) diagnostic hover documentation popup.
    SetDiagnosticHover { hover: Option<Box<TextHover>> },
    /// Scroll the hover popup body by logical lines.
    SetHoverScroll { scroll: usize },
    /// Feed or clear (`None`) signature help popup.
    SetSignature {
        help: Option<Box<TextSignatureHelp>>,
    },
}

impl TextEditorOverlayCmd for CodeEditorOverlayCmd {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn clone_box(&self) -> Box<dyn TextEditorOverlayCmd> {
        Box::new(self.clone())
    }

    fn dyn_eq(&self, other: &dyn std::any::Any) -> bool {
        other.downcast_ref::<Self>() == Some(self)
    }

    fn apply(&self, world: &mut UiWorld, id: StableNodeId) {
        CodeEditor::apply_overlay(world, id, self);
    }
}

/// Short-lived borrowed controller bound to one [`AppContext`] and editor node.
pub struct CodeEditorBind<'a> {
    cx: &'a mut AppContext,
    node: StableNodeId,
}

impl<'a> CodeEditorBind<'a> {
    pub fn node(&self) -> StableNodeId {
        self.node
    }

    pub fn context_mut(&mut self) -> &mut AppContext {
        self.cx
    }

    pub fn set_fold(&mut self, fold: TextCodeFold, collapse: bool) -> Result<bool, FrameworkError> {
        crate::editor_commands::code_intel::set_node_text_fold(self.cx, self.node, fold, collapse)
    }

    pub fn unfold_folds_containing(&mut self, offsets: &[usize]) -> Result<(), FrameworkError> {
        crate::editor_commands::code_intel::unfold_text_folds_containing(
            self.cx, self.node, offsets,
        )
    }

    pub fn minimap_navigate(
        &mut self,
        kind: TextEditorKind,
        pointer_id: u64,
        target: ScrollOffset,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::caret::text_editor_minimap_navigate(
            self.cx, self.node, kind, pointer_id, target,
        )
    }
}

/// Namespace for code-editor overlay mutation helpers, commands, and short-lived bindings.
pub struct CodeEditor;

impl CodeEditor {
    /// Bind a short-lived controller to `node` inside `cx`.
    pub fn bind(cx: &mut AppContext, node: StableNodeId) -> CodeEditorBind<'_> {
        CodeEditorBind { cx, node }
    }

    pub fn completion_active(cx: &AppContext, document: DocumentId) -> bool {
        crate::editor_commands::code_intel::focused_text_completion_active(cx, document)
    }

    pub fn signature_showing(cx: &AppContext, document: DocumentId) -> bool {
        crate::editor_commands::code_intel::focused_text_signature_showing(cx, document)
    }

    pub fn move_completion(
        cx: &mut AppContext,
        document: DocumentId,
        down: bool,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::code_intel::move_focused_text_completion(cx, document, down)
    }

    pub fn accept_completion(
        cx: &mut AppContext,
        document: DocumentId,
        row: Option<usize>,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::code_intel::accept_focused_text_completion(cx, document, row)
    }

    pub fn dismiss_completion(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::code_intel::dismiss_focused_text_completion(cx, document)
    }

    pub fn reopen_completion(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::code_intel::reopen_focused_text_completion(cx, document)
    }

    pub fn scroll_completion(
        cx: &mut AppContext,
        document: DocumentId,
        rows: isize,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::code_intel::scroll_focused_text_completion(cx, document, rows)
    }

    pub fn completion_hit_at(
        cx: &AppContext,
        document: DocumentId,
        x: f32,
        y: f32,
    ) -> Result<Option<usize>, FrameworkError> {
        crate::editor_commands::code_intel::completion_hit_at(cx, document, x, y)
    }

    pub fn scroll_overlay_at(
        cx: &mut AppContext,
        document: DocumentId,
        x: f32,
        y: f32,
        rows: isize,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::code_intel::scroll_text_overlay_at(cx, document, x, y, rows)
    }

    pub fn update_diagnostic_hover(
        cx: &mut AppContext,
        document: DocumentId,
        x: f32,
        y: f32,
    ) -> Result<(), FrameworkError> {
        crate::editor_commands::code_intel::update_text_diagnostic_hover(cx, document, x, y)
    }

    pub fn update_diagnostic_hover_hit(
        cx: &mut AppContext,
        document: DocumentId,
        x: f32,
        y: f32,
        target: Option<StableNodeId>,
    ) -> Result<(), FrameworkError> {
        crate::editor_commands::code_intel::update_text_diagnostic_hover_hit(
            cx, document, x, y, target,
        )
    }

    pub fn toggle_fold(
        cx: &mut AppContext,
        document: DocumentId,
        offset: Option<usize>,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::code_intel::toggle_focused_text_fold(cx, document, offset)
    }

    pub fn unfold_all_folds(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::code_intel::unfold_all_focused_text_folds(cx, document)
    }

    pub fn collapsed_folds(cx: &AppContext, document: DocumentId) -> Vec<TextCodeFold> {
        crate::editor_commands::code_intel::focused_text_collapsed_folds(cx, document)
    }

    pub fn advance_snippet(
        cx: &mut AppContext,
        document: DocumentId,
        reverse: bool,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::code_intel::advance_focused_text_snippet(cx, document, reverse)
    }

    pub fn insert_snippet(
        cx: &mut AppContext,
        document: DocumentId,
        snippet: &TextSnippet,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::code_intel::insert_focused_text_snippet(cx, document, snippet)
    }

    pub fn cancel_snippet(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::code_intel::cancel_focused_text_snippet(cx, document)
    }

    pub fn typed(
        cx: &mut AppContext,
        document: DocumentId,
        typed: char,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::caret::code_edit_typed(cx, document, typed)
    }

    pub fn indent(
        cx: &mut AppContext,
        document: DocumentId,
        outdent: bool,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::caret::code_edit_indent(cx, document, outdent)
    }

    pub fn toggle_comment(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::caret::code_edit_toggle_comment(cx, document)
    }

    pub fn move_lines(
        cx: &mut AppContext,
        document: DocumentId,
        direction: TextLineDirection,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::caret::move_focused_text_lines(cx, document, direction)
    }

    pub fn duplicate_lines(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::caret::duplicate_focused_text_lines(cx, document)
    }

    pub fn delete_lines(cx: &mut AppContext, document: DocumentId) -> Result<bool, FrameworkError> {
        crate::editor_commands::caret::delete_focused_text_lines(cx, document)
    }

    pub fn join_lines(cx: &mut AppContext, document: DocumentId) -> Result<bool, FrameworkError> {
        crate::editor_commands::caret::join_focused_text_lines(cx, document)
    }

    pub fn transform_case(
        cx: &mut AppContext,
        document: DocumentId,
        upper: bool,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::caret::transform_focused_text_case(cx, document, upper)
    }

    pub fn sort_lines(
        cx: &mut AppContext,
        document: DocumentId,
        descending: bool,
        unique: bool,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::caret::sort_focused_text_lines(cx, document, descending, unique)
    }

    pub fn goto_matching_bracket(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::caret::goto_focused_text_matching_bracket(cx, document)
    }

    pub fn cancel_selection_drag(cx: &mut AppContext, document: DocumentId) -> bool {
        crate::editor_commands::caret::cancel_focused_text_selection_drag(cx, document)
    }

    pub fn close_atom(
        cx: &mut AppContext,
        document: DocumentId,
        token: &str,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::caret::close_focused_text_atom(cx, document, token)
    }

    pub fn collapse_selections(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::find::collapse_focused_text_selections(cx, document)
    }

    pub fn select_range(
        cx: &mut AppContext,
        document: DocumentId,
        start: usize,
        end: usize,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::find::select_focused_text_range(cx, document, start, end)
    }

    pub fn add_cursor(
        cx: &mut AppContext,
        document: DocumentId,
        above: bool,
        shaper: Option<&mut dyn TextShaper>,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::find::add_focused_text_cursor(cx, document, above, shaper)
    }

    pub fn select_occurrence(
        cx: &mut AppContext,
        document: DocumentId,
        previous: bool,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::find::select_focused_text_occurrence(cx, document, previous)
    }

    pub fn select_all_occurrences(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::find::select_all_focused_text_occurrences(cx, document)
    }

    pub fn expand_selection(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::find::expand_focused_text_selection(cx, document)
    }

    pub fn shrink_selection(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::find::shrink_focused_text_selection(cx, document)
    }

    /// Select the next match of `query` in `editor`, focused or not (a search
    /// field has the focus while it is typed into). A selection that is not a
    /// match itself is where the search starts.
    pub fn find_next(
        cx: &mut AppContext,
        editor: StableNodeId,
        query: &str,
        options: TextSearchOptions,
        scope: TextFindScope,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::find::select_text_match(cx, editor, query, options, scope, true)
    }

    pub fn find_previous(
        cx: &mut AppContext,
        editor: StableNodeId,
        query: &str,
        options: TextSearchOptions,
        scope: TextFindScope,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::find::select_text_match(cx, editor, query, options, scope, false)
    }

    pub fn replace_match(
        cx: &mut AppContext,
        editor: StableNodeId,
        query: &str,
        options: TextSearchOptions,
        replacement: &str,
        preserve_case: bool,
    ) -> Result<bool, FrameworkError> {
        crate::editor_commands::find::replace_text_match(
            cx,
            editor,
            query,
            options,
            replacement,
            preserve_case,
        )
    }

    pub fn replace_all_matches(
        cx: &mut AppContext,
        editor: StableNodeId,
        query: &str,
        options: TextSearchOptions,
        replacement: &str,
        scope: TextFindScope,
        preserve_case: bool,
    ) -> Result<usize, FrameworkError> {
        crate::editor_commands::find::replace_all_text_matches(
            cx,
            editor,
            query,
            options,
            replacement,
            scope,
            preserve_case,
        )
    }
    pub fn set_fold_collapsed(
        mutations: &mut MutationQueue,
        id: StableNodeId,
        folds: Arc<[TextCodeFold]>,
    ) {
        mutations.update_text_editor_overlay(id, CodeEditorOverlayCmd::SetFoldCollapsed { folds });
    }

    pub fn set_text_input_fold_collapsed(
        mutations: &mut MutationQueue,
        id: StableNodeId,
        folds: Arc<[TextCodeFold]>,
    ) {
        Self::set_fold_collapsed(mutations, id, folds);
    }

    pub fn set_inlays(mutations: &mut MutationQueue, id: StableNodeId, inlays: Arc<[TextInlay]>) {
        mutations.update_text_editor_overlay(id, CodeEditorOverlayCmd::SetInlays { inlays });
    }

    pub fn set_text_input_inlays(
        mutations: &mut MutationQueue,
        id: StableNodeId,
        inlays: Arc<[TextInlay]>,
    ) {
        Self::set_inlays(mutations, id, inlays);
    }

    pub fn set_snippet(
        mutations: &mut MutationQueue,
        id: StableNodeId,
        session: Option<TextSnippetSession>,
    ) {
        mutations.update_text_editor_overlay(
            id,
            CodeEditorOverlayCmd::SetSnippet {
                session: session.map(Box::new),
            },
        );
    }

    pub fn set_text_input_snippet(
        mutations: &mut MutationQueue,
        id: StableNodeId,
        session: Option<TextSnippetSession>,
    ) {
        Self::set_snippet(mutations, id, session);
    }

    pub fn set_completions(
        mutations: &mut MutationQueue,
        id: StableNodeId,
        items: Arc<[TextCompletion]>,
    ) {
        mutations.update_text_editor_overlay(id, CodeEditorOverlayCmd::SetCompletions { items });
    }

    pub fn set_text_input_completions(
        mutations: &mut MutationQueue,
        id: StableNodeId,
        items: Arc<[TextCompletion]>,
    ) {
        Self::set_completions(mutations, id, items);
    }

    pub fn set_completion_view(
        mutations: &mut MutationQueue,
        id: StableNodeId,
        selected: usize,
        scroll: usize,
    ) {
        mutations.update_text_editor_overlay(
            id,
            CodeEditorOverlayCmd::SetCompletionView { selected, scroll },
        );
    }

    pub fn set_text_input_completion_view(
        mutations: &mut MutationQueue,
        id: StableNodeId,
        selected: usize,
        scroll: usize,
    ) {
        Self::set_completion_view(mutations, id, selected, scroll);
    }

    pub fn set_completion_dismissed(mutations: &mut MutationQueue, id: StableNodeId) {
        mutations.update_text_editor_overlay(id, CodeEditorOverlayCmd::SetCompletionDismissed);
    }

    pub fn set_text_input_completion_dismissed(mutations: &mut MutationQueue, id: StableNodeId) {
        Self::set_completion_dismissed(mutations, id);
    }

    pub fn set_completion_reopened(mutations: &mut MutationQueue, id: StableNodeId) {
        mutations.update_text_editor_overlay(id, CodeEditorOverlayCmd::SetCompletionReopened);
    }

    pub fn set_text_input_completion_reopened(mutations: &mut MutationQueue, id: StableNodeId) {
        Self::set_completion_reopened(mutations, id);
    }

    pub fn set_hover(mutations: &mut MutationQueue, id: StableNodeId, hover: Option<TextHover>) {
        mutations.update_text_editor_overlay(
            id,
            CodeEditorOverlayCmd::SetHover {
                hover: hover.map(Box::new),
            },
        );
    }

    pub fn set_text_input_hover(
        mutations: &mut MutationQueue,
        id: StableNodeId,
        hover: Option<TextHover>,
    ) {
        Self::set_hover(mutations, id, hover);
    }

    pub fn set_diagnostic_hover(
        mutations: &mut MutationQueue,
        id: StableNodeId,
        hover: Option<TextHover>,
    ) {
        mutations.update_text_editor_overlay(
            id,
            CodeEditorOverlayCmd::SetDiagnosticHover {
                hover: hover.map(Box::new),
            },
        );
    }

    pub fn set_text_input_diagnostic_hover(
        mutations: &mut MutationQueue,
        id: StableNodeId,
        hover: Option<TextHover>,
    ) {
        Self::set_diagnostic_hover(mutations, id, hover);
    }

    pub fn set_hover_scroll(mutations: &mut MutationQueue, id: StableNodeId, scroll: usize) {
        mutations.update_text_editor_overlay(id, CodeEditorOverlayCmd::SetHoverScroll { scroll });
    }

    pub fn set_text_input_hover_scroll(
        mutations: &mut MutationQueue,
        id: StableNodeId,
        scroll: usize,
    ) {
        Self::set_hover_scroll(mutations, id, scroll);
    }

    pub fn set_signature(
        mutations: &mut MutationQueue,
        id: StableNodeId,
        help: Option<TextSignatureHelp>,
    ) {
        mutations.update_text_editor_overlay(
            id,
            CodeEditorOverlayCmd::SetSignature {
                help: help.map(Box::new),
            },
        );
    }

    pub fn set_text_input_signature(
        mutations: &mut MutationQueue,
        id: StableNodeId,
        help: Option<TextSignatureHelp>,
    ) {
        Self::set_signature(mutations, id, help);
    }

    pub fn apply_overlay(world: &mut UiWorld, id: StableNodeId, cmd: &CodeEditorOverlayCmd) {
        match cmd {
            CodeEditorOverlayCmd::SetFoldCollapsed { folds } => {
                let offered = world
                    .widget_visual_as::<TextInputVisual>(id)
                    .map(|v| Arc::clone(&v.folds))
                    .unwrap_or_else(|| Arc::from([]));
                let mut collapsed: Vec<TextCodeFold> = folds
                    .iter()
                    .copied()
                    .filter(|fold| offered.contains(fold))
                    .collect();
                collapsed.compact_sort_by_key(|fold| (fold.start, fold.end));
                collapsed.dedup();
                let changed = world
                    .nodes()
                    .text_fold_view(id)
                    .map(|entry| entry.collapsed.as_slice() != collapsed.as_slice())
                    .unwrap_or(!collapsed.is_empty());
                if collapsed.is_empty() && offered.is_empty() {
                    world.nodes_mut().set_text_fold_view(id, None);
                } else {
                    world
                        .nodes_mut()
                        .set_text_fold_view(id, Some(TextFoldViewState { offered, collapsed }));
                }
                if changed {
                    world.mark(id, DirtyMask::TEXT | DirtyMask::RENDER);
                }
            }
            CodeEditorOverlayCmd::SetInlays { inlays } => {
                let value = world
                    .nodes()
                    .text_input(id)
                    .map(|state| state.value_shared())
                    .unwrap_or_default();
                let normalized = normalize_text_inlays(&value, inlays);
                let changed = world
                    .nodes()
                    .text_inlays(id)
                    .map(|fed| fed.as_ref() != normalized.as_slice())
                    .unwrap_or(!normalized.is_empty());
                if changed {
                    if normalized.is_empty() {
                        world.nodes_mut().set_text_inlays(id, None);
                    } else {
                        world
                            .nodes_mut()
                            .set_text_inlays(id, Some(normalized.into()));
                    }
                    world.mark(id, DirtyMask::TEXT | DirtyMask::RENDER);
                }
            }
            CodeEditorOverlayCmd::SetSnippet { session } => {
                if world.nodes().text_snippet_session(id) != session.as_deref() {
                    let previous_choices = world
                        .nodes()
                        .text_snippet_session(id)
                        .and_then(|s| s.choice_items());
                    let next_choices = session.as_deref().and_then(|s| s.choice_items());
                    if let Some(items) = next_choices {
                        world.nodes_mut().set_text_completion_view(
                            id,
                            Some(TextCompletionViewState {
                                items,
                                selected: 0,
                                scroll: 0,
                                dismissed: false,
                            }),
                        );
                    } else if previous_choices.is_some() {
                        world.nodes_mut().set_text_completion_view(id, None);
                    }
                    world
                        .nodes_mut()
                        .set_text_snippet_session(id, session.as_deref().cloned());
                    world.mark(id, DirtyMask::TEXT | DirtyMask::RENDER);
                }
            }
            CodeEditorOverlayCmd::SetCompletions { items } => {
                if items.is_empty() {
                    if world.nodes().text_completion_view(id).is_some() {
                        world.nodes_mut().set_text_completion_view(id, None);
                        world.mark(id, DirtyMask::RENDER);
                    }
                    return;
                }
                let next = match world.nodes().text_completion_view(id) {
                    Some(state) if state.items == *items => None,
                    Some(_) | None => Some(TextCompletionViewState {
                        items: Arc::clone(items),
                        selected: 0,
                        scroll: 0,
                        dismissed: false,
                    }),
                };
                if let Some(next) = next {
                    world.nodes_mut().set_text_completion_view(id, Some(next));
                    world.mark(id, DirtyMask::RENDER);
                }
            }
            CodeEditorOverlayCmd::SetCompletionView { selected, scroll } => {
                let changed = world
                    .nodes()
                    .text_completion_view(id)
                    .is_some_and(|state| state.selected != *selected || state.scroll != *scroll);
                if changed {
                    if let Some(state) = world.nodes_mut().text_completion_view_mut(id) {
                        state.selected = *selected;
                        state.scroll = *scroll;
                    }
                    world.mark(id, DirtyMask::RENDER);
                }
            }
            CodeEditorOverlayCmd::SetCompletionDismissed => {
                let changed = world
                    .nodes()
                    .text_completion_view(id)
                    .is_some_and(|state| !state.dismissed);
                if changed {
                    if let Some(state) = world.nodes_mut().text_completion_view_mut(id) {
                        state.dismissed = true;
                    }
                    world.mark(id, DirtyMask::RENDER);
                }
            }
            CodeEditorOverlayCmd::SetCompletionReopened => {
                let changed = world
                    .nodes()
                    .text_completion_view(id)
                    .is_some_and(|state| state.dismissed);
                if changed {
                    if let Some(state) = world.nodes_mut().text_completion_view_mut(id) {
                        state.dismissed = false;
                        state.selected = 0;
                        state.scroll = 0;
                    }
                    world.mark(id, DirtyMask::RENDER);
                }
            }
            CodeEditorOverlayCmd::SetHover { hover } => {
                let changed = match (hover.as_deref(), world.nodes().text_hover_view(id)) {
                    (None, None) => false,
                    (None, Some(_)) => true,
                    (Some(doc), Some(state)) => &state.doc != doc || state.scroll != 0,
                    (Some(_), None) => true,
                };
                if !changed {
                    return;
                }
                match hover.as_deref() {
                    Some(doc) => {
                        world.nodes_mut().set_text_hover_view(
                            id,
                            Some(TextHoverViewState {
                                doc: doc.clone(),
                                scroll: 0,
                                diagnostic: false,
                            }),
                        );
                    }
                    None => world.nodes_mut().set_text_hover_view(id, None),
                }
                world.mark(id, DirtyMask::RENDER);
            }
            CodeEditorOverlayCmd::SetDiagnosticHover { hover } => {
                let current = world.nodes().text_hover_view(id).cloned();
                let changed = match (hover.as_deref(), current.as_ref()) {
                    (None, Some(state)) => state.diagnostic,
                    (None, None) => false,
                    (Some(doc), Some(state)) => !state.diagnostic || &state.doc != doc,
                    (Some(_), None) => true,
                };
                if !changed {
                    return;
                }
                match hover.as_deref() {
                    Some(doc) => {
                        let scroll = current
                            .filter(|state| state.diagnostic && state.doc == *doc)
                            .map(|state| state.scroll)
                            .unwrap_or(0);
                        world.nodes_mut().set_text_hover_view(
                            id,
                            Some(TextHoverViewState {
                                doc: doc.clone(),
                                scroll,
                                diagnostic: true,
                            }),
                        );
                    }
                    None => {
                        if current.is_some_and(|state| state.diagnostic) {
                            world.nodes_mut().set_text_hover_view(id, None);
                        }
                    }
                }
                world.mark(id, DirtyMask::RENDER);
            }
            CodeEditorOverlayCmd::SetHoverScroll { scroll } => {
                let changed = world
                    .nodes()
                    .text_hover_view(id)
                    .is_some_and(|state| state.scroll != *scroll);
                if changed {
                    if let Some(state) = world.nodes_mut().text_hover_view_mut(id) {
                        state.scroll = *scroll;
                    }
                    world.mark(id, DirtyMask::RENDER);
                }
            }
            CodeEditorOverlayCmd::SetSignature { help } => {
                let changed = match (help.as_deref(), world.nodes().text_signature(id)) {
                    (None, None) => false,
                    (None, Some(_)) => true,
                    (Some(next), Some(fed)) => next != fed,
                    (Some(_), None) => true,
                };
                if changed {
                    world
                        .nodes_mut()
                        .set_text_signature(id, help.as_deref().cloned());
                    world.mark(id, DirtyMask::RENDER);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_overlay::{CodeEditorOverlayState, EditorExtensionSlot, TextEditorOverlay};
    use crate::{AppContext, DocumentId, NodeKind};

    #[test]
    fn editor_extension_slot_attaches_updates_and_cleans_up_on_despawn() {
        let mut context = AppContext::new();
        let doc = DocumentId::new(924).unwrap();
        let mut queue = MutationQueue::new();
        let root = StableNodeId::new(1).unwrap();
        let standalone = StableNodeId::new(2).unwrap();
        let parent = StableNodeId::new(3).unwrap();
        let nested = StableNodeId::new(4).unwrap();
        queue.create(root, doc, NodeKind::Document);
        queue.create(standalone, doc, NodeKind::Text);
        queue.create(parent, doc, NodeKind::Element { tag: "div".into() });
        queue.create(nested, doc, NodeKind::Text);
        queue.insert(root, standalone, None);
        queue.insert(root, parent, None);
        queue.insert(parent, nested, None);

        let fold = TextCodeFold::new(0, 10);
        let inlay = TextInlay::new(0, "hint:");
        let completion = TextCompletion::new("println!", "macro").detail("println!()");
        let hover = TextHover::new(0, "example", "fn example()");

        CodeEditor::set_fold_collapsed(&mut queue, standalone, Arc::from([fold]));
        CodeEditor::set_inlays(&mut queue, standalone, Arc::from([inlay]));
        CodeEditor::set_completions(&mut queue, standalone, Arc::from([completion]));
        CodeEditor::set_hover(&mut queue, standalone, Some(hover.clone()));
        CodeEditor::set_hover(&mut queue, nested, Some(hover));
        context.commit_mutations(queue).unwrap();

        {
            let nodes = context.world().nodes();
            let slot = nodes
                .attachment::<EditorExtensionSlot<CodeEditorOverlayState>>(standalone)
                .expect("standalone should hold EditorExtensionSlot");
            assert!(slot.state.has_active_popup());
            assert!(!slot.state.is_empty());
            assert_eq!(slot.state.inlays.as_ref().map(|v| v.len()), Some(1));
            assert!(nodes.text_completion_view(standalone).is_some());
            assert!(nodes.text_hover_view(standalone).is_some());
            assert_eq!(nodes.attachments_of::<EditorExtensionSlot>().count(), 2);
        }

        let mut clear = MutationQueue::new();
        CodeEditor::set_inlays(&mut clear, standalone, Arc::from([]));
        CodeEditor::set_completions(&mut clear, standalone, Arc::from([]));
        CodeEditor::set_hover(&mut clear, standalone, None);
        context.commit_mutations(clear).unwrap();

        {
            let nodes = context.world().nodes();
            assert!(nodes.text_hover_view(standalone).is_none());
            assert!(nodes.text_completion_view(standalone).is_none());
        }

        let mut despawn = MutationQueue::new();
        despawn.despawn_subtree(standalone);
        despawn.despawn_subtree(parent);
        context.commit_mutations(despawn).unwrap();

        let nodes = context.world().nodes();
        assert!(
            nodes
                .attachment::<EditorExtensionSlot<CodeEditorOverlayState>>(standalone)
                .is_none()
        );
        assert!(
            nodes
                .attachment::<EditorExtensionSlot<CodeEditorOverlayState>>(nested)
                .is_none()
        );
        assert!(nodes.text_hover_view(nested).is_none());
        assert_eq!(nodes.attachments_of::<EditorExtensionSlot>().count(), 0);
    }

    #[test]
    fn a_text_area_brings_the_editing_commands_with_its_first_node() {
        use crate::framework::hooks::CodeEditorOps;
        let mut cx = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        cx.create_component(doc, crate::TextInput::new("one"))
            .unwrap();
        assert!(cx.capabilities.get::<CodeEditorOps>().is_none());
        cx.create_component(doc, crate::TextArea::new("two"))
            .unwrap();
        assert!(cx.capabilities.get::<CodeEditorOps>().is_some());
    }

    #[test]
    fn a_single_line_field_changes_case_without_a_text_area() {
        use nana_ui_input::{
            InputModifiers, InputPayload, KeyInput, KeyState, LogicalKey, PhysicalKey,
        };
        let mut cx = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        let field = cx
            .create_component(doc, crate::TextInput::new("word"))
            .unwrap();
        cx.focus_node(doc, field.stable_id()).unwrap();
        cx.select_all_focused_text(doc).unwrap();
        crate::HeadlessInput::bind(&mut cx, doc)
            .route(
                &mut cx,
                InputPayload::Key(KeyInput {
                    physical: PhysicalKey("KeyU".into()),
                    logical: LogicalKey("U".into()),
                    state: KeyState::Pressed,
                    repeat: false,
                    modifiers: InputModifiers {
                        control: true,
                        shift: true,
                        ..InputModifiers::empty()
                    },
                }),
            )
            .unwrap();
        assert_eq!(
            cx.read(field, |field| field.state.value.to_string())
                .unwrap(),
            "WORD"
        );
    }
}
