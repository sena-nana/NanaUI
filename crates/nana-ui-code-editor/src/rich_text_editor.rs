//! `RichTextEditor`: editing an application-owned [`RichText`] in place.
//!
//! The editor is a plain text node showing the document — the same node kind,
//! the same `SetRichText` path and the same retained `nana-text` layout a
//! `RichTextView` uses. Its lines are therefore the display's lines
//! by construction, not by two layouts agreeing: what the streamer types is
//! what the dialogue box will show.
//!
//! What the component adds is the editing state the application does not
//! own: the selection, the IME preedit (drawn styled like what it will
//! commit to, underlined), the attributes the next typed character takes, and
//! an undo history of document snapshots. Every change of the document is
//! reported as [`RichTextEditorEvent::Changed`]; the application keeps the
//! value and hands it back, and an equal value hands nothing back.
//!
//! Caret, selection and hit testing read the node's retained layout. The
//! scene draws the caret and the selection from that same layout at
//! extraction, so they never lag the glyphs. Editor-only objects (marker
//! chips) take no room on the line and show only here.

use std::ops::Range;
use std::sync::Arc;

use nana_text::TextLayout;
use nana_ui_core::{RichObject, RichSpanStyle, RichText};
use nana_ui_input::{CompositionInput, HostServices, InputModifiers};
use nana_ui_runtime::__framework::hooks::{
    CustomInputSurfaceOps, CustomTextInputKey, PointerOps, PreCapturePointerHook, RichEditorOps,
};
use nana_ui_runtime::__framework::{
    TextEditAction, cx_commit_mutations, cx_focus_node, cx_note_rich_editor_scroll,
    cx_press_pointer, cx_release_pointer, cx_release_pointer_capture, cx_rich_drag_scroll,
    cx_scroll_node_by, cx_set_rich_drag_scroll, cx_world, logical_rect, surrounding_window,
    view_components::project_common, world_component_content_box,
    world_document_text_pointer_context, world_inline_content, world_is_mounted,
    world_pointer_capture, world_pointer_layout_position, world_rich_editor_marks,
    world_scroll_request, world_text, world_text_layout,
};
use nana_ui_runtime::scene_contract::{RichEditorMarks, TypeBehavior};
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentView, DocumentId, Entity,
    FrameworkError, InlineContent, InteractionState, LayoutBox, MutationQueue, NodeKind, NodeStyle,
    ScrollOffset, StableNodeId, UiWorld, ViewContext,
};
use unicode_segmentation::UnicodeSegmentation;

mod clipboard;
pub use clipboard::RichClipboardCommand;

/// Undo steps kept per editor.
const HISTORY_LIMIT: usize = 200;

/// What the application asks of a [`RichTextEditor`] through
/// [`RichTextEditor::edit`].
#[derive(Debug, Clone, PartialEq)]
pub enum RichEditCommand {
    /// Lay `style` over the selection, field by field (a toolbar's bold, a
    /// colour, an effect). With nothing selected it becomes what the next
    /// typed character is styled with.
    SetAttrs(RichSpanStyle),
    /// Drop every span over the selection (or the typing attributes).
    ClearFormatting,
    /// Clear only the named character attributes.
    ClearAttrs(RichAttrMask),
    /// Apply to the current or selected LF paragraphs. None inherits the node.
    SetParagraphAlignment(Option<nana_ui_core::TextAlignSpec>),
    /// Replace the selection with `text`, styled as typing would style it.
    InsertText(String),
    /// Replace the selection with an inline object.
    InsertObject(RichObject),
    /// Replace the object at byte `offset`.
    SetObject {
        offset: usize,
        object: RichObject,
    },
    /// Set a ruby annotation above the selection (`Some`), replacing any it
    /// overlaps, or remove every annotation it touches (`None`). Horizontal
    /// text only.
    SetRuby(Option<String>),
    /// Select a byte range (snapped to characters).
    Select(Range<usize>),
    SelectAll,
    Undo,
    Redo,
}

/// Where text typed at a caret takes its attributes from. Attributes the
/// caret was given (a toolbar's bold with nothing selected) apply under
/// either; a rich paste keeps the styling it carries under either.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RichTypingStylePolicy {
    /// The character before the caret, else the one after: typing continues
    /// the text it lands in.
    #[default]
    Inherit,
    /// The node's own style: neighbouring spans do not carry over, for an
    /// editor mostly typed into as plain text.
    Plain,
}

/// One attribute of [`RichSelectionAttrs`], as a bit of [`RichAttrMask`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct RichAttrMask(pub u16);

impl RichAttrMask {
    pub const FAMILY: Self = Self(1 << 0);
    pub const SIZE: Self = Self(1 << 1);
    pub const WEIGHT: Self = Self(1 << 2);
    pub const ITALIC: Self = Self(1 << 3);
    pub const LETTER_SPACING: Self = Self(1 << 4);
    pub const FEATURES: Self = Self(1 << 5);
    pub const COLOR: Self = Self(1 << 6);
    pub const DECORATION: Self = Self(1 << 7);
    pub const DECORATION_COLOR: Self = Self(1 << 8);
    pub const STROKE: Self = Self(1 << 9);
    pub const SHADOWS: Self = Self(1 << 10);
    pub const EFFECT: Self = Self(1 << 11);
    pub const STRETCH: Self = Self(1 << 12);
    pub const BACKGROUND_COLOR: Self = Self(1 << 13);
    /// The emphasis tier: mark style and position together.
    pub const EMPHASIS: Self = Self(1 << 14);
    pub const EMPHASIS_COLOR: Self = Self(1 << 15);

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Drop the selected fields, preserving every other attribute.
    fn cleared(self, mut style: RichSpanStyle) -> RichSpanStyle {
        if self.contains(Self::SIZE) {
            style.shape.size_px = None;
            style.shape.size_em = None;
        }
        if self.contains(Self::FAMILY) {
            style.shape.family = None;
            style.shape.family_alias = None;
        }
        if self.contains(Self::WEIGHT) {
            style.shape.weight = None;
        }
        if self.contains(Self::STRETCH) {
            style.shape.stretch_percent = None;
        }
        if self.contains(Self::ITALIC) {
            style.shape.italic = None;
        }
        if self.contains(Self::LETTER_SPACING) {
            style.shape.letter_spacing_px = None;
        }
        if self.contains(Self::FEATURES) {
            style.shape.features = None;
        }
        if self.contains(Self::COLOR) {
            style.paint.color = None;
        }
        if self.contains(Self::BACKGROUND_COLOR) {
            style.paint.background_color = None;
        }
        if self.contains(Self::DECORATION) {
            style.paint.decoration = None;
        }
        if self.contains(Self::DECORATION_COLOR) {
            style.paint.decoration_color = None;
        }
        if self.contains(Self::STROKE) {
            style.paint.stroke = None;
        }
        if self.contains(Self::SHADOWS) {
            style.paint.shadows = None;
        }
        if self.contains(Self::EFFECT) {
            style.effect = None;
        }
        if self.contains(Self::EMPHASIS) {
            style.emphasis = Default::default();
        }
        if self.contains(Self::EMPHASIS_COLOR) {
            style.paint.emphasis_color = None;
        }
        style
    }
}

/// The attributes across a selection, tri-state per field: a field set in
/// `style` and not in `mixed` is that value everywhere; unset and not mixed
/// is unset everywhere; a bit in `mixed` means the selection disagrees. What
/// a toolbar shows as pressed, released or indeterminate.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RichSelectionAttrs {
    pub style: RichSpanStyle,
    pub mixed: RichAttrMask,
    pub paragraph_alignment: Option<nana_ui_core::TextAlignSpec>,
    pub paragraph_alignment_mixed: bool,
}

/// What a [`RichTextEditor`] reports.
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "one event per selection change; boxing `attrs` breaks every consumer's match"
)]
pub enum RichTextEditorEvent {
    /// The document changed. The application keeps this value.
    Changed(RichText),
    /// The selection or the attributes at it changed.
    SelectionChanged {
        selection: Range<usize>,
        attrs: RichSelectionAttrs,
    },
    /// An inline object was clicked.
    ObjectActivated { id: u64, offset: usize },
    /// An edit removed an inline object (with its character).
    ObjectRemoved { id: u64, offset: usize },
    /// A paste found nothing it could insert as text: the application may
    /// paste from its own clipboard formats (an image) with
    /// [`RichEditCommand::InsertObject`].
    PasteRequested,
}

#[derive(Debug, Clone, PartialEq)]
struct Snapshot {
    value: RichText,
    anchor: usize,
    focus: usize,
}

/// A pointer selecting by drag and where it last was: a move that only
/// re-reports that point (after cancelling preedit changed the layout under
/// it) does not move the selection.
#[derive(Debug, Clone, Copy, PartialEq)]
struct DragState {
    pointer: u64,
    position: (f32, f32),
}

/// Runtime-owned editing state: not the application's, and kept when the
/// application hands the component back with the same document.
#[derive(Debug, Clone, PartialEq, Default)]
struct EditState {
    anchor: usize,
    focus: usize,
    /// IME composition: the preedit text and its cursor (bytes into it).
    preedit: Option<(String, usize)>,
    /// What the next typed character is styled with, when the caret was
    /// given attributes of its own.
    typing: Option<RichSpanStyle>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// The last edit was typing at a caret, so the next one joins its step.
    coalesce: bool,
    dragging: Option<DragState>,
    click: Option<(u64, std::time::Duration, f32, f32, u8)>,
    drag_range: Option<Range<usize>>,
    drag_unit: u8,
    preferred_x: Option<f32>,
    /// Counts each move of the caret and each change of the document or
    /// preedit; input routing restarts the caret blink when it changes.
    caret_revision: u64,
}

/// Short-lived borrowed controller for a [`RichTextEditor`] node.
pub struct RichTextEditorBind<'a> {
    cx: &'a mut AppContext,
    editor: Entity<RichTextEditor>,
}

impl<'a> RichTextEditorBind<'a> {
    pub fn entity(&self) -> Entity<RichTextEditor> {
        self.editor
    }

    pub fn edit(&mut self, command: RichEditCommand) -> Result<bool, FrameworkError> {
        RichTextEditor::edit(self.cx, self.editor, command)
    }

    pub fn clipboard(
        &mut self,
        command: RichClipboardCommand,
        services: &mut dyn HostServices,
    ) -> Result<bool, FrameworkError> {
        RichTextEditor::clipboard(self.cx, self.editor, command, services)
    }

    pub fn prepare_context_menu(&mut self, x: f32, y: f32) -> Result<(), FrameworkError> {
        RichTextEditor::prepare_context_menu(self.cx, self.editor, x, y)
    }
}

/// A rich text field: edits a [`RichText`] the application owns.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RichTextEditor {
    /// The document. The editor reports every change with
    /// [`RichTextEditorEvent::Changed`].
    pub value: RichText,
    pub read_only: bool,
    pub disabled: bool,
    /// Spoken name (`aria-label`): the editor draws no label of its own.
    /// Independent of any placeholder or hint drawn over it. `None` leaves
    /// the name to whatever names the editor (`El::labelled_by`).
    pub accessible_name: Option<Arc<str>>,
    /// Said after the name by assistive technology (`aria-description`),
    /// never drawn. `None` says nothing more.
    pub accessible_description: Option<Arc<str>>,
    /// What typing, the IME and a plain-text paste are styled with.
    pub typing_style_policy: RichTypingStylePolicy,
    pub style: NodeStyle,
    /// Requested viewport offset. User scrolling leaves the selection intact.
    pub scroll_offset: ScrollOffset,
    state: EditState,
}

impl RichTextEditor {
    pub fn new(value: impl Into<RichText>) -> Self {
        let mut style = NodeStyle::default();
        Arc::make_mut(&mut style.layout).cursor = Some(nana_ui_core::CursorSpec::Text);
        Arc::make_mut(&mut style.layout).overflow_x = nana_ui_core::OverflowSpec::Hidden;
        Arc::make_mut(&mut style.layout).overflow_y = nana_ui_core::OverflowSpec::Hidden;
        Self {
            value: value.into(),
            read_only: false,
            disabled: false,
            typing_style_policy: RichTypingStylePolicy::default(),
            style,
            scroll_offset: ScrollOffset::default(),
            accessible_name: None,
            accessible_description: None,
            state: EditState::default(),
        }
    }

    pub fn bind(cx: &mut AppContext, editor: Entity<RichTextEditor>) -> RichTextEditorBind<'_> {
        RichTextEditorBind { cx, editor }
    }

    /// See [`Self::accessible_name`](field@Self::accessible_name); an empty
    /// name is none.
    pub fn accessible_name(mut self, name: impl Into<Arc<str>>) -> Self {
        let name = name.into();
        self.accessible_name = (!name.is_empty()).then_some(name);
        self
    }

    /// See [`Self::accessible_description`](field@Self::accessible_description);
    /// an empty description is none.
    pub fn accessible_description(mut self, description: impl Into<Arc<str>>) -> Self {
        let description = description.into();
        self.accessible_description = (!description.is_empty()).then_some(description);
        self
    }

    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn typing_style_policy(mut self, policy: RichTypingStylePolicy) -> Self {
        self.typing_style_policy = policy;
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        let cursor = self.style.layout.cursor.clone();
        self.style = style;
        if self.style.layout.cursor.is_none() {
            Arc::make_mut(&mut self.style.layout).cursor = cursor;
        }
        self
    }

    /// The node's own font size: what every span that does not set one is
    /// typed at. Set it to the display's, so the two lay out alike.
    pub fn font_size(mut self, size: f32) -> Self {
        Arc::make_mut(&mut self.style.layout).font_size = Some(size);
        self
    }

    pub fn font_family(mut self, family: impl Into<String>) -> Self {
        Arc::make_mut(&mut self.style.layout).text_ext.font_family = Some(family.into());
        self
    }

    pub fn line_height(mut self, ratio: f32) -> Self {
        Arc::make_mut(&mut self.style.layout).line_height =
            Some(nana_ui_core::LineHeightSpec::Relative(ratio));
        self
    }

    pub fn width(mut self, width: nana_ui_core::LengthSpec) -> Self {
        Arc::make_mut(&mut self.style.layout).width = Some(width);
        self
    }

    /// The selection as `(anchor, focus)` bytes of the document.
    pub fn selection(&self) -> (usize, usize) {
        (self.state.anchor, self.state.focus)
    }

    /// The IME preedit, while one is open.
    pub fn preedit(&self) -> Option<&str> {
        self.state.preedit.as_ref().map(|(text, _)| text.as_str())
    }

    pub(crate) fn caret_revision(&self) -> u64 {
        self.state.caret_revision
    }

    fn bump_caret_revision(&mut self) {
        self.state.caret_revision = self.state.caret_revision.wrapping_add(1);
    }

    pub fn can_undo(&self) -> bool {
        self.editable() && !self.state.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        self.editable() && !self.state.redo.is_empty()
    }

    fn range(&self) -> Range<usize> {
        self.state.anchor.min(self.state.focus)..self.state.anchor.max(self.state.focus)
    }

    /// The committed-document byte a hit on the displayed text means. The
    /// display carries the preedit in place of the selection: a hit inside it
    /// is its start, a hit after it shifts back by the length difference.
    fn document_offset(&self, display_byte: usize) -> usize {
        let range = self.range();
        let byte = match &self.state.preedit {
            Some((preedit, _)) if display_byte > range.start => {
                let end = range.start + preedit.len();
                if display_byte < end {
                    range.start
                } else {
                    range.end + display_byte - end
                }
            }
            _ => display_byte,
        };
        floor_char(self.value.text(), byte.min(self.value.text().len()))
    }

    fn editable(&self) -> bool {
        !self.read_only && !self.disabled
    }

    /// What the node shows: the document with the preedit spliced in over
    /// the selection, styled as it will commit and underlined.
    fn display(&self) -> (RichText, RichEditorMarks) {
        let range = self.range();
        let Some((preedit, cursor)) = &self.state.preedit else {
            return (
                self.value.clone(),
                RichEditorMarks {
                    selection: range,
                    caret: self.editable().then_some(self.state.focus),
                    show_editor_objects: true,
                },
            );
        };
        let mut display = self.value.clone();
        display.replace_range(range.clone(), preedit);
        let inserted = range.start..range.start + preedit.len();
        let mut style = self.typing_style();
        let mut decoration = style.paint.decoration.unwrap_or_default();
        decoration.underline = true;
        style.paint.decoration = Some(decoration);
        display.set_span(inserted, style);
        (
            display,
            RichEditorMarks {
                selection: range.start..range.start,
                caret: Some(range.start + (*cursor).min(preedit.len())),
                show_editor_objects: true,
            },
        )
    }

    /// What a character typed at the caret is styled with: the caret's own
    /// attributes, else (under [`RichTypingStylePolicy::Inherit`]) the
    /// character before it (the one typing continues), else the one after.
    fn typing_style(&self) -> RichSpanStyle {
        if self.typing_style_policy == RichTypingStylePolicy::Plain {
            return self.state.typing.clone().unwrap_or_default();
        }
        if let Some(typing) = &self.state.typing {
            return typing.clone();
        }
        let at = self.range().start;
        let before = self.value.text()[..at]
            .char_indices()
            .next_back()
            .map(|(index, _)| index);
        before
            .and_then(|index| self.value.style_at(index))
            .or_else(|| {
                (at < self.value.text().len())
                    .then(|| self.value.style_at(at))
                    .flatten()
            })
            .cloned()
            .unwrap_or_default()
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            value: self.value.clone(),
            anchor: self.state.anchor,
            focus: self.state.focus,
        }
    }

    fn remember(&mut self, coalesce: bool) {
        if !(coalesce && self.state.coalesce) {
            let snapshot = self.snapshot();
            self.state.undo.push(snapshot);
            if self.state.undo.len() > HISTORY_LIMIT {
                self.state.undo.remove(0);
            }
        }
        self.state.redo.clear();
        self.state.coalesce = coalesce;
    }

    fn set_caret(&mut self, offset: usize) {
        self.state.preferred_x = None;
        self.state.anchor = offset;
        self.state.focus = offset;
    }

    /// Replace the selection with `piece`. `typed` styles plain typing with
    /// the caret's attributes and lets consecutive typing share an undo step.
    fn replace_selection(&mut self, piece: &RichText, typed: bool) -> bool {
        if !self.editable() {
            return false;
        }
        let range = self.range();
        if range.is_empty() && piece.text().is_empty() {
            return false;
        }
        let style = typed.then(|| self.typing_style());
        self.remember(typed && range.is_empty() && !piece.text().contains('\n'));
        self.value.replace_with(range.clone(), piece);
        let inserted = range.start..range.start + piece.text().len();
        if let Some(style) = style
            && !inserted.is_empty()
        {
            self.value.set_span(inserted.clone(), style);
        }
        self.set_caret(inserted.end);
        true
    }

    fn insert_text(&mut self, text: &str) -> bool {
        let text: String = text
            .chars()
            .filter(|ch| *ch == '\n' || *ch == '\t' || !ch.is_control())
            .collect();
        if text.is_empty() {
            return false;
        }
        self.replace_selection(&RichText::new(text), true)
    }

    fn delete(&mut self, range: Range<usize>) -> bool {
        if !self.editable() || range.is_empty() {
            return false;
        }
        self.remember(false);
        self.value.replace_range(range.clone(), "");
        self.set_caret(range.start);
        true
    }

    /// An IME deleting `before`/`after` bytes around the selection. While
    /// composing, the selection is the text the preedit stands in for: it is
    /// kept, and only the bytes around it go. The rule is `nana-text`'s
    /// ([`nana_text::editable::ime`]), as for a plain text input.
    fn delete_ime_surrounding(&mut self, before: usize, after: usize) -> bool {
        if !self.editable() {
            return false;
        }
        let composing = self.state.preedit.is_some();
        let Some(deletion) = nana_text::editable::ime::surrounding_deletion(
            self.value.text(),
            self.range(),
            before,
            after,
            composing,
        ) else {
            return false;
        };
        self.remember(false);
        // The later range first, so the earlier one's offsets still hold.
        for range in [deletion.after.clone(), deletion.before.clone()] {
            if !range.is_empty() {
                self.value.replace_range(range, "");
            }
        }
        if composing {
            self.state.anchor = deletion.map_offset(self.state.anchor);
            self.state.focus = deletion.map_offset(self.state.focus);
            self.state.preferred_x = None;
        } else {
            self.set_caret(deletion.before.start);
        }
        true
    }

    fn apply_command(&mut self, command: RichEditCommand) -> bool {
        match command {
            RichEditCommand::SetAttrs(style) => {
                let range = self.range();
                if range.is_empty() {
                    let typing = self.typing_style().overlay(&style);
                    self.state.typing = Some(typing);
                    return true;
                }
                if !self.editable() {
                    return false;
                }
                self.remember(false);
                self.value.apply_span(range, &style);
                true
            }
            RichEditCommand::SetParagraphAlignment(align) => {
                if !self.editable()
                    || self
                        .value
                        .selected_paragraphs(self.range())
                        .all(|i| self.value.paragraph_alignment(i) == align)
                {
                    return false;
                }
                self.remember(false);
                self.value.set_paragraph_alignments(self.range(), align);
                true
            }
            RichEditCommand::ClearAttrs(mask) => {
                if !self.editable() {
                    return false;
                }
                let range = self.range();
                if range.is_empty() {
                    self.state.typing = Some(mask.cleared(self.typing_style()));
                } else {
                    self.remember(false);
                    let piece = self.value.slice(range.clone());
                    for (span, style) in piece.spans().iter() {
                        self.value.set_span(
                            span.start + range.start..span.end + range.start,
                            mask.cleared(style.clone()),
                        );
                    }
                }
                true
            }
            RichEditCommand::ClearFormatting => {
                let range = self.range();
                if !self.editable() {
                    return false;
                }
                self.remember(false);
                self.value.set_paragraph_alignments(range.clone(), None);
                if range.is_empty() {
                    self.state.typing = Some(RichSpanStyle::default());
                    return true;
                }
                self.value.set_span(range, RichSpanStyle::default());
                true
            }
            RichEditCommand::InsertText(text) => self.insert_text(&text),
            RichEditCommand::InsertObject(object) => {
                let mut piece = RichText::default();
                piece.insert_object(0, object);
                self.replace_selection(&piece, true)
            }
            RichEditCommand::SetObject { offset, object } => {
                if !self.editable() || self.value.object_at(offset).is_none() {
                    return false;
                }
                self.remember(false);
                self.value.set_object(offset, object)
            }
            RichEditCommand::SetRuby(annotation) => {
                let range = self.range();
                if !self.editable() {
                    return false;
                }
                match annotation.filter(|text| !text.is_empty()) {
                    Some(text) if !range.is_empty() => {
                        self.remember(false);
                        self.value.set_ruby(range, text);
                    }
                    Some(_) => return false,
                    None => {
                        if !self.value.rubies().iter().any(|(base, _)| {
                            if range.is_empty() {
                                base.contains(&range.start)
                            } else {
                                base.start < range.end && range.start < base.end
                            }
                        }) {
                            return false;
                        }
                        self.remember(false);
                        self.value.clear_ruby(range);
                    }
                }
                true
            }
            RichEditCommand::Select(range) => {
                let len = self.value.text().len();
                self.state.anchor = floor_char(self.value.text(), range.start.min(len));
                self.state.focus = floor_char(self.value.text(), range.end.min(len));
                self.state.typing = None;
                self.state.coalesce = false;
                true
            }
            RichEditCommand::SelectAll => {
                self.state.anchor = 0;
                self.state.focus = self.value.text().len();
                self.state.typing = None;
                true
            }
            RichEditCommand::Undo => self.undo(),
            RichEditCommand::Redo => self.redo(),
        }
    }

    fn undo(&mut self) -> bool {
        let Some(snapshot) = self.state.undo.pop() else {
            return false;
        };
        let current = self.snapshot();
        self.state.redo.push(current);
        self.restore(snapshot);
        true
    }

    fn redo(&mut self) -> bool {
        let Some(snapshot) = self.state.redo.pop() else {
            return false;
        };
        let current = self.snapshot();
        self.state.undo.push(current);
        self.restore(snapshot);
        true
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.value = snapshot.value;
        self.state.anchor = snapshot.anchor;
        self.state.focus = snapshot.focus;
        self.state.typing = None;
        self.state.coalesce = false;
    }

    /// The attributes across the selection, or what typing at the caret
    /// would use.
    pub fn selection_attrs(&self) -> RichSelectionAttrs {
        let paragraphs = self.value.selected_paragraphs(self.range());
        let alignment = self.value.paragraph_alignment(paragraphs.start);
        let mixed = paragraphs
            .clone()
            .any(|i| self.value.paragraph_alignment(i) != alignment);
        let range = self.range();
        if range.is_empty() {
            return RichSelectionAttrs {
                style: self.typing_style(),
                mixed: RichAttrMask::default(),
                paragraph_alignment: alignment,
                paragraph_alignment_mixed: mixed,
            };
        }
        let mut attrs = summarize(&self.value, range);
        attrs.paragraph_alignment = alignment;
        attrs.paragraph_alignment_mixed = mixed;
        attrs
    }

    /// Emit what changed between `before` and now.
    fn report(
        &self,
        before: &Snapshot,
        attrs: &RichSelectionAttrs,
        cx: &mut ViewContext<'_, Self>,
    ) {
        if self.value != before.value {
            for (offset, object) in before.value.objects() {
                let kept = self
                    .value
                    .objects()
                    .iter()
                    .any(|(_, current)| current.id == object.id);
                if !kept {
                    cx.emit(RichTextEditorEvent::ObjectRemoved {
                        id: object.id,
                        offset: *offset,
                    });
                }
            }
            cx.emit(RichTextEditorEvent::Changed(self.value.clone()));
        }
        let now = self.selection_attrs();
        if (self.state.anchor, self.state.focus) != (before.anchor, before.focus) || now != *attrs {
            cx.emit(RichTextEditorEvent::SelectionChanged {
                selection: self.range(),
                attrs: now,
            });
        }
    }

    /// Apply `command` to a rich text editor, as its toolbar or the
    /// application's shortcuts do. Returns whether anything changed.
    pub fn edit(
        cx: &mut AppContext,
        entity: Entity<RichTextEditor>,
        command: RichEditCommand,
    ) -> Result<bool, FrameworkError> {
        Self::edit_with(cx, entity, |view, _| view.apply_command(command))
    }

    /// Run `command` on `entity`'s clipboard through the host's `services`.
    /// Returns whether it did anything.
    pub fn clipboard(
        cx: &mut AppContext,
        entity: Entity<RichTextEditor>,
        command: RichClipboardCommand,
        services: &mut dyn HostServices,
    ) -> Result<bool, FrameworkError> {
        clipboard::run_clipboard(cx, entity, command, services)
    }

    /// Keep the scroll offset `id` was scrolled to.
    pub fn note_scroll(
        cx: &mut AppContext,
        id: StableNodeId,
        applied: ScrollOffset,
    ) -> Result<(), FrameworkError> {
        cx.update_component(Entity::<RichTextEditor>::from_stable_id(id), |area, _| {
            area.scroll_offset = applied;
        })
    }

    /// The focused rich text editor of `document`.
    pub fn focused(cx: &AppContext, document: DocumentId) -> Option<Entity<RichTextEditor>> {
        let id = cx_world(cx).focused(document)?;
        let entity = Entity::from_stable_id(id);
        cx.read(entity, |view: &RichTextEditor| !view.disabled)
            .ok()
            .filter(|enabled| *enabled)
            .map(|_| entity)
    }

    /// Position a context-menu caret without destroying an existing selection.
    pub fn prepare_context_menu(
        cx: &mut AppContext,
        entity: Entity<RichTextEditor>,
        x: f32,
        y: f32,
    ) -> Result<(), FrameworkError> {
        let byte = Self::hit(cx, entity.stable_id(), x, y).map(|hit| hit.0);
        if cx.read(entity, |view| view.range().is_empty())?
            && let Some(byte) = byte
        {
            Self::edit(cx, entity, RichEditCommand::Select(byte..byte))?;
        }
        Ok(())
    }

    pub(crate) fn focused_composing(cx: &AppContext, document: DocumentId) -> bool {
        Self::focused(cx, document)
            .is_some_and(|entity| cx.read(entity, |v| v.preedit().is_some()).unwrap_or(false))
    }

    pub(crate) fn edit_action_enabled(
        cx: &AppContext,
        node: StableNodeId,
        action: TextEditAction,
    ) -> Option<bool> {
        let entity = cx.view_entity::<RichTextEditor>(node)?;
        let enabled = cx
            .read(entity, |view| {
                if view.disabled || view.preedit().is_some() {
                    return false;
                }
                match action {
                    TextEditAction::Undo => view.can_undo(),
                    TextEditAction::Redo => view.can_redo(),
                    TextEditAction::Copy => !view.range().is_empty(),
                    TextEditAction::Cut => view.editable() && !view.range().is_empty(),
                    TextEditAction::Paste => view.editable(),
                    TextEditAction::SelectAll => !view.value.text().is_empty(),
                }
            })
            .unwrap_or(false);
        Some(enabled)
    }

    fn caret_revision_of(cx: &AppContext, document: DocumentId) -> u64 {
        Self::focused(cx, document)
            .and_then(|entity| cx.read(entity, RichTextEditor::caret_revision).ok())
            .unwrap_or(0)
    }

    fn accepts_input(cx: &AppContext, document: DocumentId) -> bool {
        Self::focused(cx, document)
            .is_some_and(|entity| cx.read(entity, RichTextEditor::editable).unwrap_or(false))
    }

    fn caret_bounds(cx: &AppContext, document: DocumentId) -> Option<LayoutBox> {
        let entity = Self::focused(cx, document)?;
        let id = entity.stable_id();
        let (content, scroll) = world_document_text_pointer_context(cx_world(cx), id)?;
        let caret = cx.read(entity, |view| view.display().1.caret).ok()??;
        let placed =
            world_text_layout(cx_world(cx), id).and_then(|(_, layout)| caret_box(layout, caret));
        let bounds = match placed {
            Some((x, top, height)) => LayoutBox {
                x: content.x + x - scroll.x,
                y: content.y + top - scroll.y,
                width: nana_ui_core::HAIRLINE,
                height,
            },
            None => content,
        };
        Some(
            nana_ui_runtime::__framework::world_project_input_bounds(cx_world(cx), id, bounds)
                .unwrap_or(bounds),
        )
    }

    fn key(
        cx: &mut AppContext,
        document: DocumentId,
        key: &str,
        text: Option<&str>,
        modifiers: InputModifiers,
        services: &mut dyn HostServices,
    ) -> Result<Option<bool>, FrameworkError> {
        let Some(entity) = Self::focused(cx, document) else {
            return Ok(None);
        };
        if cx.read(entity, |view| view.state.preedit.is_some())? {
            return Ok(Some(false));
        }
        let primary = (modifiers.control || modifiers.meta) && !modifiers.alt;
        let shift = modifiers.shift;
        if primary && (!shift || key.eq_ignore_ascii_case("z")) {
            let lower = key.to_ascii_lowercase();
            match lower.as_str() {
                "z" if shift => return Self::edit(cx, entity, RichEditCommand::Redo).map(Some),
                "z" => return Self::edit(cx, entity, RichEditCommand::Undo).map(Some),
                "y" => return Self::edit(cx, entity, RichEditCommand::Redo).map(Some),
                "a" => return Self::edit(cx, entity, RichEditCommand::SelectAll).map(Some),
                "c" | "x" | "v" => {
                    let command = match lower.as_str() {
                        "c" => RichClipboardCommand::Copy,
                        "x" => RichClipboardCommand::Cut,
                        _ => RichClipboardCommand::Paste,
                    };
                    return Self::clipboard(cx, entity, command, services).map(Some);
                }
                _ => {}
            }
        }
        let geometry = Geometry::of(cx_world(cx), entity.stable_id());
        let page_height = world_component_content_box(cx_world(cx), entity.stable_id())
            .map_or(100.0, |content| content.height);
        let handled = match key {
            "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" | "Home" | "End" | "PageUp"
            | "PageDown" => Self::edit_with(cx, entity, |view, _| {
                let text = view.value.text().to_owned();
                let range = view.range();
                let focus = view.state.focus;
                let collapsed = range.is_empty();
                let vertical = matches!(key, "ArrowUp" | "ArrowDown" | "PageUp" | "PageDown");
                let x = view
                    .state
                    .preferred_x
                    .or_else(|| {
                        geometry
                            .as_ref()
                            .and_then(|g| caret_box(&g.layout, focus).map(|c| c.0))
                    })
                    .unwrap_or(0.0);
                view.state.preferred_x = vertical.then_some(x);
                let target = match key {
                    "ArrowLeft" if primary => previous_word(&text, focus),
                    "ArrowRight" if primary => next_word(&text, focus),
                    "ArrowLeft" if !shift && !collapsed => range.start,
                    "ArrowRight" if !shift && !collapsed => range.end,
                    "ArrowLeft" => previous_grapheme(&text, focus),
                    "ArrowRight" => next_grapheme(&text, focus),
                    "Home" if primary => 0,
                    "End" if primary => text.len(),
                    "ArrowUp" if primary => {
                        let start = text[..focus].rfind('\n').map_or(0, |i| i + 1);
                        if start < focus {
                            start
                        } else {
                            text[..start.saturating_sub(1)]
                                .rfind('\n')
                                .map_or(0, |i| i + 1)
                        }
                    }
                    "ArrowDown" if primary => text[focus..]
                        .find('\n')
                        .map_or(text.len(), |i| focus + i + 1),
                    "ArrowUp" | "ArrowDown" | "PageUp" | "PageDown" => geometry
                        .as_ref()
                        .filter(|geometry| *geometry.text == *text)
                        .and_then(|geometry| {
                            geometry.move_vertical(
                                focus,
                                x,
                                matches!(key, "ArrowDown" | "PageDown"),
                                matches!(key, "PageUp" | "PageDown").then_some(page_height),
                            )
                        })
                        .unwrap_or(if matches!(key, "ArrowDown" | "PageDown") {
                            text.len()
                        } else {
                            0
                        }),
                    "Home" | "End" => geometry
                        .as_ref()
                        .filter(|geometry| *geometry.text == *text)
                        .and_then(|geometry| geometry.line_edge(focus, key == "End"))
                        .unwrap_or(if key == "End" { text.len() } else { 0 }),
                    _ => focus,
                };
                let target = floor_char(&text, target.min(text.len()));
                view.state.focus = target;
                if !shift {
                    view.state.anchor = target;
                }
                view.state.typing = None;
                view.state.coalesce = false;
                true
            })?,
            "Backspace" | "Delete" => Self::edit_with(cx, entity, |view, _| {
                let text = view.value.text().to_owned();
                let range = view.range();
                let range = if !range.is_empty() {
                    range
                } else if key == "Backspace" {
                    let start = if primary {
                        previous_word(&text, range.start)
                    } else {
                        previous_grapheme(&text, range.start)
                    };
                    start..range.start
                } else {
                    let end = if primary {
                        next_word(&text, range.end)
                    } else {
                        next_grapheme(&text, range.end)
                    };
                    range.end..end
                };
                view.delete(range)
            })?,
            "Enter" if !primary => Self::edit_with(cx, entity, |view, _| view.insert_text("\n"))?,
            "Tab" | "Escape" => return Ok(Some(false)),
            _ => match text {
                Some(text) if !primary => {
                    Self::edit_with(cx, entity, |view, _| view.insert_text(text))?
                }
                _ => false,
            },
        };
        Ok(Some(handled))
    }

    fn composition(
        cx: &mut AppContext,
        document: DocumentId,
        composition: &CompositionInput,
    ) -> Result<Option<bool>, FrameworkError> {
        let Some(entity) = Self::focused(cx, document) else {
            return Ok(None);
        };
        if !cx.read(entity, RichTextEditor::editable)? {
            return Ok(Some(false));
        }
        let handled = Self::edit_with(cx, entity, |view, _| match composition {
            CompositionInput::Start => {
                view.state.preedit = Some((String::new(), 0));
                true
            }
            CompositionInput::Update { text, selection } => {
                let cursor = selection.map_or(text.len(), |(_, end)| end.min(text.len()));
                view.state.preedit = if text.is_empty() {
                    Some((String::new(), 0))
                } else {
                    Some((text.clone(), cursor))
                };
                true
            }
            CompositionInput::Commit(text) => {
                view.state.preedit = None;
                view.state.coalesce = false;
                view.insert_text(text);
                view.state.coalesce = false;
                true
            }
            CompositionInput::Disabled => {
                let leftover = view
                    .state
                    .preedit
                    .take()
                    .map(|(text, _)| text)
                    .filter(|text| !text.is_empty());
                if let Some(text) = leftover {
                    view.insert_text(&text);
                }
                true
            }
            CompositionInput::End => view.state.preedit.take().is_some(),
            CompositionInput::DeleteSurrounding {
                before_bytes,
                after_bytes,
            } => view.delete_ime_surrounding(*before_bytes, *after_bytes),
            CompositionInput::Enabled => false,
        })?;
        Ok(Some(handled))
    }

    #[allow(clippy::too_many_arguments)]
    fn pointer(
        cx: &mut AppContext,
        document: DocumentId,
        target: Option<StableNodeId>,
        pointer: u64,
        phase: u8,
        x: f32,
        y: f32,
        shift: bool,
        now: std::time::Duration,
    ) -> Result<bool, FrameworkError> {
        let entity = if phase == 0 {
            target
                .map(Entity::<RichTextEditor>::from_stable_id)
                .filter(|entity| {
                    cx.read(*entity, |view: &RichTextEditor| !view.disabled)
                        .unwrap_or(false)
                })
        } else {
            Self::focused(cx, document).filter(|entity| {
                cx.read(*entity, |view| {
                    view.state
                        .dragging
                        .is_some_and(|drag| drag.pointer == pointer)
                })
                .unwrap_or(false)
            })
        };
        let Some(entity) = entity else {
            return Ok(false);
        };
        let id = entity.stable_id();
        if phase >= 2 {
            cx_set_rich_drag_scroll(cx, None);
        }
        let mut scrolled = false;
        if phase == 1 {
            let (px, py) = world_pointer_layout_position(cx_world(cx), id, x, y).unwrap_or((x, y));
            if let Some(content) = world_component_content_box(cx_world(cx), id) {
                let dy = if py < content.y {
                    (py - content.y).max(-32.0)
                } else if py > content.y + content.height {
                    (py - content.y - content.height).min(32.0)
                } else {
                    0.0
                };
                let dx = if px < content.x {
                    (px - content.x).max(-32.0)
                } else if px > content.x + content.width {
                    (px - content.x - content.width).min(32.0)
                } else {
                    0.0
                };
                if (dx != 0.0 || dy != 0.0)
                    && cx_scroll_node_by(cx, id, ScrollOffset { x: dx, y: dy })?
                {
                    scrolled = true;
                    cx_set_rich_drag_scroll(
                        cx,
                        Some((
                            document,
                            id,
                            pointer,
                            x,
                            y,
                            now + std::time::Duration::from_millis(16),
                        )),
                    );
                } else {
                    cx_set_rich_drag_scroll(cx, None);
                }
            }
        }
        let hit = Self::hit(cx, id, x, y);
        if phase == 0 {
            cx_focus_node(cx, document, id)?;
            cx_press_pointer(cx, document, pointer, id)?;
            let mut mutations = MutationQueue::new();
            mutations.capture_pointer(pointer, id);
            cx_commit_mutations(cx, mutations)?;
        }
        if phase >= 2 {
            cx_release_pointer(cx, document, pointer);
            cx_release_pointer_capture(cx, document, pointer);
        }
        Self::edit_with(cx, entity, |view, vcx| {
            match phase {
                0 => {
                    view.state.dragging = Some(DragState {
                        pointer,
                        position: (x, y),
                    });
                    view.state.preedit = None;
                    view.state.preferred_x = None;
                    let count = match view.state.click {
                        Some((p, at, px, py, count))
                            if p == pointer
                                && now.saturating_sub(at)
                                    <= std::time::Duration::from_millis(500)
                                && (px - x).abs() < 4.0
                                && (py - y).abs() < 4.0 =>
                        {
                            count % 3 + 1
                        }
                        _ => 1,
                    };
                    view.state.click = Some((pointer, now, x, y, count));
                    view.state.drag_unit = count;
                    if let Some((byte, object)) = hit {
                        let range = selection_unit(view.value.text(), byte, count);
                        view.state.drag_range = Some(range.clone());
                        view.state.focus = range.end;
                        if !shift {
                            view.state.anchor = range.start;
                        }
                        if let Some((id, offset)) = object {
                            vcx.emit(RichTextEditorEvent::ObjectActivated { id, offset });
                        }
                    }
                }
                1 => {
                    let moved = scrolled
                        || view
                            .state
                            .dragging
                            .is_some_and(|drag| drag.position != (x, y));
                    if moved && let Some((byte, _)) = hit {
                        let range = selection_unit(view.value.text(), byte, view.state.drag_unit);
                        if view.state.drag_unit == 1 {
                            view.state.focus = byte;
                        } else if let Some(start) = &view.state.drag_range {
                            if byte < start.start {
                                view.state.anchor = start.end;
                                view.state.focus = range.start;
                            } else if view.state.drag_unit > 1 {
                                view.state.anchor = start.start;
                                view.state.focus = range.end;
                            } else {
                                view.state.focus = byte;
                            }
                        }
                    }
                    view.state.dragging = Some(DragState {
                        pointer,
                        position: (x, y),
                    });
                }
                2 | _ => {
                    view.state.dragging = None;
                }
            }
            view.state.typing = None;
            view.state.coalesce = false;
            true
        })
    }

    fn hit(
        cx: &AppContext,
        id: StableNodeId,
        x: f32,
        y: f32,
    ) -> Option<(usize, Option<(u64, usize)>)> {
        let (content, scroll) = world_document_text_pointer_context(cx_world(cx), id)?;
        let (layout_x, layout_y) =
            world_pointer_layout_position(cx_world(cx), id, x, y).unwrap_or((x, y));
        let local_x = layout_x - content.x + scroll.x;
        let local_y = layout_y - content.y + scroll.y;
        let geometry = Geometry::of(cx_world(cx), id)?;
        let byte = geometry
            .layout
            .hit_test_text(&geometry.text, local_x, local_y)
            .caret
            .byte;
        let object = geometry.layout.objects.iter().find_map(|placed| {
            let rect = placed.rect;
            let half = (rect.width * 0.5).max(4.0);
            let centre = rect.x + rect.width * 0.5;
            let line = geometry.layout.lines.get(placed.line as usize)?;
            let inside = (local_x - centre).abs() <= half
                && local_y >= line.metrics.top_y_px
                && local_y <= line.metrics.top_y_px + line.metrics.height_px;
            inside.then_some((placed.id, placed.offset))
        });
        cx.read(Entity::<RichTextEditor>::from_stable_id(id), |view| {
            let byte = view.document_offset(byte);
            let object = object.and_then(|(id, display_offset)| {
                let offset = view.document_offset(display_offset);
                view.value
                    .object_at(offset)
                    .filter(|object| object.id == id)
                    .map(|_| (id, offset))
            });
            (byte, object)
        })
        .ok()
    }

    pub(super) fn edit_with(
        cx: &mut AppContext,
        entity: Entity<RichTextEditor>,
        edit: impl FnOnce(&mut RichTextEditor, &mut ViewContext<'_, RichTextEditor>) -> bool,
    ) -> Result<bool, FrameworkError> {
        cx.update_component(entity, |view, vcx| {
            let before = view.snapshot();
            let preedit = view.state.preedit.clone();
            let attrs = view.selection_attrs();
            let changed = edit(view, vcx);
            if view.selection() != (before.anchor, before.focus)
                || view.state.preedit != preedit
                || view.value != before.value
            {
                view.bump_caret_revision();
            }
            view.report(&before, &attrs, vcx);
            changed
        })
    }

    pub(crate) fn drag_deadline(cx: &AppContext) -> Option<std::time::Duration> {
        cx_rich_drag_scroll(cx).and_then(|(doc, id, pointer, _, _, deadline)| {
            (world_is_mounted(cx_world(cx), id)
                && cx_world(cx).focused(doc) == Some(id)
                && world_pointer_capture(cx_world(cx), doc, pointer) == Some(id))
            .then_some(deadline)
        })
    }

    fn advance_drag(cx: &mut AppContext, now: std::time::Duration) -> Option<StableNodeId> {
        let (doc, id, pointer, x, y, deadline) = cx_rich_drag_scroll(cx)?;
        if Self::drag_deadline(cx).is_none() {
            cx_set_rich_drag_scroll(cx, None);
            return None;
        }
        if deadline > now {
            return None;
        }
        Self::pointer(cx, doc, Some(id), pointer, 1, x, y, false, now)
            .ok()
            .filter(|done| *done)
            .map(|_| id)
    }
}

/// The tri-state summary of the spans over `range`.
fn summarize(value: &RichText, range: Range<usize>) -> RichSelectionAttrs {
    let mut pieces: Vec<RichSpanStyle> = Vec::new();
    let mut cursor = range.start;
    for (span, style) in value.spans().iter() {
        if span.end <= range.start || span.start >= range.end {
            continue;
        }
        if span.start > cursor {
            pieces.push(RichSpanStyle::default());
        }
        pieces.push(style.clone());
        cursor = span.end;
    }
    if cursor < range.end {
        pieces.push(RichSpanStyle::default());
    }
    let Some(first) = pieces.first().cloned() else {
        return RichSelectionAttrs::default();
    };
    let mut mixed = 0u16;
    for piece in &pieces[1..] {
        let checks = [
            (
                (
                    piece.shape.family_alias.as_ref(),
                    piece.shape.family.as_ref(),
                ) != (
                    first.shape.family_alias.as_ref(),
                    first.shape.family.as_ref(),
                ),
                RichAttrMask::FAMILY,
            ),
            (
                (piece.shape.size_px, piece.shape.size_em)
                    != (first.shape.size_px, first.shape.size_em),
                RichAttrMask::SIZE,
            ),
            (
                piece.shape.weight != first.shape.weight,
                RichAttrMask::WEIGHT,
            ),
            (
                piece.shape.stretch_percent != first.shape.stretch_percent,
                RichAttrMask::STRETCH,
            ),
            (
                piece.shape.italic != first.shape.italic,
                RichAttrMask::ITALIC,
            ),
            (
                piece.shape.letter_spacing_px != first.shape.letter_spacing_px,
                RichAttrMask::LETTER_SPACING,
            ),
            (
                piece.shape.features != first.shape.features,
                RichAttrMask::FEATURES,
            ),
            (piece.paint.color != first.paint.color, RichAttrMask::COLOR),
            (
                piece.paint.background_color != first.paint.background_color,
                RichAttrMask::BACKGROUND_COLOR,
            ),
            (
                piece.paint.decoration != first.paint.decoration,
                RichAttrMask::DECORATION,
            ),
            (
                piece.paint.decoration_color != first.paint.decoration_color,
                RichAttrMask::DECORATION_COLOR,
            ),
            (
                piece.paint.stroke != first.paint.stroke,
                RichAttrMask::STROKE,
            ),
            (
                piece.paint.shadows != first.paint.shadows,
                RichAttrMask::SHADOWS,
            ),
            (piece.effect != first.effect, RichAttrMask::EFFECT),
            (piece.emphasis != first.emphasis, RichAttrMask::EMPHASIS),
            (
                piece.paint.emphasis_color != first.paint.emphasis_color,
                RichAttrMask::EMPHASIS_COLOR,
            ),
        ];
        for (differs, bit) in checks {
            if differs {
                mixed |= bit.0;
            }
        }
    }
    let mask = RichAttrMask(mixed);
    RichSelectionAttrs {
        style: mask.cleared(first),
        mixed: mask,
        ..Default::default()
    }
}

fn floor_char(text: &str, mut offset: usize) -> usize {
    offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

fn previous_grapheme(text: &str, offset: usize) -> usize {
    text[..offset]
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(index, _)| index)
}

fn next_grapheme(text: &str, offset: usize) -> usize {
    text[offset..]
        .grapheme_indices(true)
        .nth(1)
        .map_or(text.len(), |(index, _)| offset + index)
}

fn previous_word(text: &str, offset: usize) -> usize {
    let mut last = 0;
    for (index, word) in text[..offset].split_word_bound_indices() {
        if !word.trim().is_empty() {
            last = index;
        }
    }
    last
}

fn next_word(text: &str, offset: usize) -> usize {
    for (index, word) in text[offset..].split_word_bound_indices() {
        if !word.trim().is_empty() {
            return offset + index + word.len();
        }
    }
    text.len()
}

fn selection_unit(text: &str, byte: usize, count: u8) -> Range<usize> {
    let byte = floor_char(text, byte.min(text.len()));
    if count == 3 {
        let start = text[..byte].rfind('\n').map_or(0, |i| i + 1);
        let end = text[byte..].find('\n').map_or(text.len(), |i| byte + i + 1);
        return start..end;
    }
    if count == 2 {
        return text
            .split_word_bound_indices()
            .find_map(|(start, word)| {
                (byte >= start && byte < start + word.len()).then_some(start..start + word.len())
            })
            .unwrap_or(byte..byte);
    }
    byte..byte
}

pub use nana_ui_scene_ir::{rich_editor_caret_box as caret_box, text_layout_line_of as line_of};

/// The node's laid-out text, read for navigation and hit testing.
struct Geometry {
    layout: Arc<TextLayout>,
    text: Arc<str>,
}

impl Geometry {
    fn of(world: &UiWorld, id: StableNodeId) -> Option<Self> {
        let (_, layout) = world_text_layout(world, id)?;
        let text = Arc::<str>::from(world_text(world, id)?);
        Some(Self {
            layout: Arc::clone(layout),
            text,
        })
    }

    fn move_vertical(&self, byte: usize, x: f32, down: bool, page: Option<f32>) -> Option<usize> {
        let (_, top, height) = caret_box(&self.layout, byte)?;
        let y = if let Some(page) = page {
            top + height * 0.5 + if down { page } else { -page }
        } else {
            let line = line_of(&self.layout, byte)?;
            let target = if down { line + 1 } else { line.checked_sub(1)? };
            let line = self.layout.lines.get(target)?;
            line.metrics.top_y_px + line.metrics.height_px * 0.5
        };
        Some(self.layout.hit_test_text(&self.text, x, y).caret.byte)
    }

    fn line_edge(&self, byte: usize, end: bool) -> Option<usize> {
        let line = &self.layout.lines[line_of(&self.layout, byte)?];
        if !end {
            return Some(line.source.start);
        }
        let mut edge = floor_char(&self.text, line.source.end.min(self.text.len()));
        if self.text[..edge].ends_with('\n') && edge > line.source.start {
            edge -= 1;
        }
        Some(edge)
    }
}

static RICH_EDITOR_PRE_CAPTURE: PreCapturePointerHook = PreCapturePointerHook {
    rank: 1,
    skip_activation_click: true,
    handle: RichTextEditor::pointer,
};

static RICH_EDITOR_INPUT_SURFACE: CustomInputSurfaceOps = CustomInputSurfaceOps {
    rank: 2,
    text_input_key: Some(|cx, document| {
        RichTextEditor::accepts_input(cx, document).then(|| CustomTextInputKey {
            kind_tag: 2,
            blinks_caret: true,
            node: cx_world(cx).focused(document),
            bounds: RichTextEditor::caret_bounds(cx, document),
            revision: RichTextEditor::caret_revision_of(cx, document),
        })
    }),
    text_input_context: Some(|cx, document| {
        if !RichTextEditor::accepts_input(cx, document) {
            return None;
        }
        Some(nana_ui_input::TextInputContext {
            owner: cx_world(cx).focused(document).map_or(0, StableNodeId::get),
            purpose: nana_ui_input::TextInputPurpose::Normal,
            cursor_area: RichTextEditor::caret_bounds(cx, document).map(logical_rect),
            surrounding: RichTextEditor::focused(cx, document).and_then(|entity| {
                cx.read(entity, |view: &RichTextEditor| {
                    let (anchor, focus) = view.selection();
                    surrounding_window(view.value.text(), focus, anchor)
                })
                .ok()
                .flatten()
            }),
        })
    }),
    pointer_move: None,
    pre_press_text: None,
    pre_press_canonical_key: None,
    press_keystroke: Some(|cx, document, key, text, modifiers, services| {
        Ok(
            RichTextEditor::key(cx, document, key, text, modifiers, services)?
                .filter(|handled| *handled)
                .map(|_| nana_ui_input::InputDisposition {
                    handled: true,
                    prevent_default: true,
                    claimed: false,
                }),
        )
    }),
    edit_action: Some(|cx, document, key, modifiers, services| {
        RichTextEditor::key(cx, document, key, None, modifiers, services)
    }),
    composition: Some(|cx, document, composition| {
        Ok(
            RichTextEditor::composition(cx, document, composition)?.map(|handled| {
                nana_ui_input::InputDisposition {
                    handled,
                    prevent_default: true,
                    claimed: false,
                }
            }),
        )
    }),
};

static RICH_EDITOR_POINTER_OPS: PointerOps = PointerOps {
    prepare_context_menu: Some(|cx, id, x, y| {
        RichTextEditor::prepare_context_menu(cx, Entity::from_stable_id(id), x, y)
    }),
    is_scrollable_editor: true,
    note_scroll: Some(cx_note_rich_editor_scroll),
    minimap_navigate: Some(crate::text_edit::caret::text_editor_minimap_navigate),
    close_text_atom: Some(crate::text_edit::caret::close_focused_text_atom),
    ..PointerOps::EMPTY
};

pub(crate) static RICH_EDITOR_OPS: RichEditorOps = RichEditorOps {
    focused_composing: RichTextEditor::focused_composing,
    edit_action_enabled: RichTextEditor::edit_action_enabled,
    drag_deadline: RichTextEditor::drag_deadline,
};

impl ComponentView for RichTextEditor {
    const TYPE_ID: Option<&'static str> = Some("nana.rich-text-editor");

    const BEHAVIOR: TypeBehavior<Self> = TypeBehavior {
        capabilities: Some(|caps| {
            caps.add_pre_capture_pointer(&RICH_EDITOR_PRE_CAPTURE);
            caps.add_input_surface(&RICH_EDITOR_INPUT_SURFACE);
            caps.add_frame_ticker(|cx, now| {
                RichTextEditor::advance_drag(cx, now).into_iter().collect()
            });
            caps.set_rich_editor_ops(&RICH_EDITOR_OPS);
            caps.set_note_rich_editor_scroll(RichTextEditor::note_scroll);
        }),
        pointer_ops: Some(&RICH_EDITOR_POINTER_OPS),
        ..TypeBehavior::NONE
    };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    /// A new document from the application replaces the editor's; the
    /// selection, preedit and history survive an equal one.
    fn reconcile(&mut self, next: Self) {
        let state = std::mem::take(&mut self.state);
        let same = self.value == next.value;
        *self = next;
        self.state = state;
        if !same {
            self.bump_caret_revision();
            let len = self.value.text().len();
            self.state.anchor = floor_char(self.value.text(), self.state.anchor.min(len));
            self.state.focus = floor_char(self.value.text(), self.state.focus.min(len));
            self.state.preedit = None;
            self.state.typing = None;
            self.state.coalesce = false;
        }
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Text
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        if world_scroll_request(world, id) != Some(self.scroll_offset) {
            mutations.set_scroll_offset(id, self.scroll_offset);
        }
        let (display, marks) = self.display();
        if world_inline_content(world, id).as_ref() != Some(&InlineContent::from(display.clone())) {
            mutations.set_rich_text(id, display);
        }
        if world_rich_editor_marks(world, id) != Some(&marks) {
            mutations.set_rich_editor_marks(id, Some(marks));
        }
        project_common(
            id,
            world,
            mutations,
            &self.style,
            InteractionState {
                pointer_events: true,
                focusable: !self.disabled,
            },
            AccessibilityState {
                role: AccessibilityRole::TextInput,
                label: self.accessible_name.clone(),
                description: self.accessible_description.clone(),
                value: Some(Arc::from(self.value.text())),
                editable: self.editable(),
                multiline: true,
                disabled: self.disabled,
                ..AccessibilityState::default()
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_core::PaintColor;

    fn editor(text: &str) -> RichTextEditor {
        RichTextEditor::new(text)
    }

    #[test]
    fn typing_inherits_the_caret_style_and_one_word_is_one_undo_step() {
        let bold = RichSpanStyle::new().bold();
        let mut view = RichTextEditor::new(RichText::new("ab").with_span(0..2, bold.clone()));
        view.apply_command(RichEditCommand::Select(2..2));
        view.insert_text("c");
        view.insert_text("d");
        assert_eq!(view.value.text(), "abcd");
        assert_eq!(
            view.value.style_at(3),
            Some(&bold),
            "typing continues the bold"
        );
        assert!(view.undo());
        assert_eq!(view.value.text(), "ab", "one step for the run of typing");
        assert!(view.redo());
        assert_eq!(view.value.text(), "abcd");
    }

    #[test]
    fn attrs_on_a_caret_style_what_is_typed_next() {
        let red = PaintColor::srgb([1.0, 0.0, 0.0, 1.0]);
        let mut view = editor("ab");
        view.apply_command(RichEditCommand::Select(1..1));
        view.apply_command(RichEditCommand::SetAttrs(RichSpanStyle::new().color(red)));
        assert_eq!(view.value.text(), "ab", "nothing to restyle yet");
        view.insert_text("X");
        assert_eq!(view.value.text(), "aXb");
        assert_eq!(
            view.value.style_at(1).and_then(|s| s.paint.color),
            Some(red)
        );
        assert_eq!(view.value.style_at(0), None);
    }

    /// Both policies, with and without attributes set on the caret: only the
    /// neighbour's style depends on the policy, never what the caret was given.
    #[test]
    fn the_typing_policy_decides_only_whether_the_neighbour_style_carries() {
        let bold = RichSpanStyle::new().bold();
        let red = PaintColor::srgb([1.0, 0.0, 0.0, 1.0]);
        for policy in [RichTypingStylePolicy::Inherit, RichTypingStylePolicy::Plain] {
            let bold_ab = || {
                RichTextEditor::new(RichText::new("ab").with_span(0..2, bold.clone()))
                    .typing_style_policy(policy)
            };
            let mut view = bold_ab();
            view.apply_command(RichEditCommand::Select(2..2));
            view.insert_text("c");
            let weight = view.value.style_at(2).and_then(|style| style.shape.weight);
            match policy {
                RichTypingStylePolicy::Inherit => assert_eq!(weight, Some(700), "{policy:?}"),
                RichTypingStylePolicy::Plain => assert_eq!(weight, None, "{policy:?}"),
            }
            view.state.preedit = Some(("k".into(), 1));
            let preedit_weight = view
                .display()
                .0
                .style_at(3)
                .and_then(|style| style.shape.weight);
            assert_eq!(
                preedit_weight, weight,
                "{policy:?}: preedit commits as typed"
            );
            assert_eq!(view.selection_attrs().style.shape.weight, weight);

            let mut view = bold_ab();
            view.apply_command(RichEditCommand::Select(2..2));
            view.apply_command(RichEditCommand::SetAttrs(RichSpanStyle::new().color(red)));
            view.insert_text("c");
            let typed = view.value.style_at(2).cloned().unwrap_or_default();
            assert_eq!(typed.paint.color, Some(red), "{policy:?}: the caret's own");
            match policy {
                RichTypingStylePolicy::Inherit => assert_eq!(typed.shape.weight, Some(700)),
                RichTypingStylePolicy::Plain => assert_eq!(typed.shape.weight, None),
            }
        }
    }

    #[test]
    fn a_selection_summary_is_tri_state() {
        let bold = RichSpanStyle::new().bold();
        let mut view = RichTextEditor::new(RichText::new("abcd").with_span(0..2, bold.clone()));
        view.apply_command(RichEditCommand::Select(0..2));
        let all_bold = view.selection_attrs();
        assert_eq!(all_bold.style.shape.weight, Some(700));
        assert!(all_bold.mixed.is_empty());
        view.apply_command(RichEditCommand::Select(0..4));
        let mixed = view.selection_attrs();
        assert!(mixed.mixed.contains(RichAttrMask::WEIGHT));
        assert_eq!(mixed.style.shape.weight, None);
        view.apply_command(RichEditCommand::SetAttrs(bold));
        assert!(
            view.selection_attrs().mixed.is_empty(),
            "bold over all of it"
        );
    }

    #[test]
    fn stretch_and_background_are_their_own_toolbar_attributes() {
        let yellow = PaintColor::srgb([1.0, 0.9, 0.2, 1.0]);
        let marked = RichSpanStyle::new().stretch(75.0).background_color(yellow);
        let mut view = RichTextEditor::new(RichText::new("abcd").with_span(0..2, marked));
        view.apply_command(RichEditCommand::Select(0..4));
        let mixed = view.selection_attrs().mixed;
        assert!(mixed.contains(RichAttrMask::STRETCH));
        assert!(mixed.contains(RichAttrMask::BACKGROUND_COLOR));
        assert!(!mixed.contains(RichAttrMask::COLOR));
        view.apply_command(RichEditCommand::ClearAttrs(RichAttrMask::BACKGROUND_COLOR));
        let style = view.value.style_at(0).expect("the stretch stays");
        assert_eq!(style.shape.stretch_percent, Some(75.0));
        assert_eq!(style.paint.background_color, None);
    }

    #[test]
    fn the_preedit_shows_styled_and_underlined_without_touching_the_document() {
        let mut view = editor("ab");
        view.apply_command(RichEditCommand::Select(1..1));
        view.state.preedit = Some(("ka".into(), 2));
        let (display, marks) = view.display();
        assert_eq!(display.text(), "akab");
        assert!(
            display
                .style_at(1)
                .and_then(|style| style.paint.decoration)
                .is_some_and(|decoration| decoration.underline)
        );
        assert_eq!(marks.caret, Some(3));
        assert_eq!(view.value.text(), "ab", "the preedit is not committed text");
    }

    #[test]
    fn objects_insert_at_the_caret_and_a_chip_is_one_character() {
        let mut view = editor("ab");
        view.apply_command(RichEditCommand::Select(1..1));
        view.apply_command(RichEditCommand::InsertObject(RichObject::chip(
            3, "wait", 0,
        )));
        assert_eq!(view.value.objects().len(), 1);
        assert_eq!(view.value.objects()[0].0, 1);
        let caret = view.selection().1;
        assert_eq!(caret, 1 + nana_ui_core::OBJECT_REPLACEMENT.len_utf8());
        let text = view.value.text().to_owned();
        assert_eq!(
            previous_grapheme(&text, caret),
            1,
            "a caret steps over it in one move"
        );
    }

    #[test]
    fn read_only_keeps_the_document_but_moves_the_selection() {
        let mut view = editor("ab").read_only(true);
        assert!(!view.insert_text("x"));
        assert!(view.apply_command(RichEditCommand::SelectAll));
        assert_eq!(view.selection(), (0, 2));
        assert!(
            !view.apply_command(RichEditCommand::SetAttrs(RichSpanStyle::new().bold())),
            "a read-only selection cannot be restyled"
        );
        assert_eq!(view.value.text(), "ab");
    }
}

#[cfg(test)]
mod typography_tests {
    use super::*;
    use nana_ui_core::TextAlignSpec;

    #[test]
    fn paragraph_selection_split_merge_and_undo() {
        let mut editor = RichTextEditor::new(RichText::new("one\ntwo\n"));
        editor.apply_command(RichEditCommand::Select(0..4));
        editor.apply_command(RichEditCommand::SetParagraphAlignment(Some(
            TextAlignSpec::Center,
        )));
        assert_eq!(
            editor.value.paragraph_alignment(0),
            Some(TextAlignSpec::Center)
        );
        assert_eq!(editor.value.paragraph_alignment(1), None);
        editor.apply_command(RichEditCommand::SelectAll);
        assert!(editor.selection_attrs().paragraph_alignment_mixed);
        editor.apply_command(RichEditCommand::Undo);
        assert_eq!(editor.value.paragraph_alignment(0), None);
        editor.apply_command(RichEditCommand::Redo);
        editor.apply_command(RichEditCommand::Select(2..2));
        editor.apply_command(RichEditCommand::InsertText("\n".into()));
        assert_eq!(
            editor.value.paragraph_alignment(1),
            Some(TextAlignSpec::Center)
        );
        editor.apply_command(RichEditCommand::Select(2..3));
        editor.delete(2..3);
        assert_eq!(
            editor.value.paragraph_alignment(0),
            Some(TextAlignSpec::Center)
        );
        editor.apply_command(RichEditCommand::Select(
            editor.value.text().len()..editor.value.text().len(),
        ));
        editor.apply_command(RichEditCommand::SetParagraphAlignment(Some(
            TextAlignSpec::End,
        )));
        assert_eq!(
            editor.value.paragraph_alignment(2),
            Some(TextAlignSpec::End)
        );
    }

    #[test]
    fn clearing_one_attribute_preserves_others_and_undo() {
        let rich = RichText::new("abc").with_span(
            0..3,
            RichSpanStyle::new()
                .bold()
                .size_em(1.5)
                .family("Body")
                .family_alias("body"),
        );
        let mut editor = RichTextEditor::new(rich.clone());
        editor.apply_command(RichEditCommand::SelectAll);
        editor.apply_command(RichEditCommand::ClearAttrs(RichAttrMask::SIZE));
        let style = editor.value.style_at(1).unwrap();
        assert_eq!(style.shape.size_em, None);
        assert_eq!(style.shape.weight, Some(700));
        assert_eq!(style.shape.family_alias.as_deref(), Some("body"));
        editor.apply_command(RichEditCommand::Undo);
        assert_eq!(editor.value, rich);
        editor.apply_command(RichEditCommand::SetAttrs(RichSpanStyle::new().size(32.0)));
        assert_eq!(editor.value.style_at(0).unwrap().shape.size_em, None);
        editor.apply_command(RichEditCommand::ClearFormatting);
        editor.apply_command(RichEditCommand::Undo);
        assert_eq!(editor.value.style_at(0).unwrap().shape.size_px, Some(32.0));
    }

    #[test]
    fn identical_resolved_fonts_and_sizes_keep_distinct_authored_values() {
        let rich = RichText::new("ab")
            .with_span(
                0..1,
                RichSpanStyle::new()
                    .family("Same")
                    .family_alias("name")
                    .size_em(1.0),
            )
            .with_span(1..2, RichSpanStyle::new().family("Same").size(28.0));
        let mut editor = RichTextEditor::new(rich);
        editor.apply_command(RichEditCommand::SelectAll);
        let attrs = editor.selection_attrs();
        assert!(attrs.mixed.contains(RichAttrMask::SIZE));
        assert!(attrs.mixed.contains(RichAttrMask::FAMILY));
    }
}
