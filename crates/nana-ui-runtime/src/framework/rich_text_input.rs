use super::*;
use crate::{NativeMarkdown, RichTextEvent, SelectableRichText};

static RICH_TEXT_DRAG_OPS: crate::framework::ActiveDragOps = crate::framework::ActiveDragOps {
    pre_gesture: true,
    cancel_on_touch_scroll: false,
    cancel_on_escape: false,
    update: |cx, doc, _, ptr, x, y, _| cx.update_rich_text_pointer(doc, ptr, x, y),
    end: |cx, doc, _, ptr, x, y, _, cancel| cx.end_rich_text_pointer(doc, ptr, x, y, cancel),
};

pub(crate) static RICH_TEXT_POINTER_OPS: crate::framework::PointerOps =
    crate::framework::PointerOps {
        cursor_at: Some(AppContext::rich_text_cursor_at),
        // A press on a link, a code action or selectable text is the
        // view's; anywhere else it is an ordinary press.
        press_early: Some(|cx, press| {
            use crate::framework::PressOutcome;
            if press.button != 0 || press.activation_click {
                return Ok(PressOutcome::Pass);
            }
            let taken = cx.begin_rich_text_pointer(
                press.document,
                press.pointer_id,
                press.target,
                press.x,
                press.y,
            )?;
            Ok(if taken {
                PressOutcome::Consumed
            } else {
                PressOutcome::Pass
            })
        }),
        ..crate::framework::PointerOps::EMPTY
    };

impl AppContext {
    pub(crate) fn rich_text_cursor_at(
        &self,
        node: StableNodeId,
        x: f32,
        y: f32,
    ) -> Option<nana_ui_input::CursorIcon> {
        if self
            .world
            .computed_style(node)
            .is_some_and(|style| style.cursor_specified())
            || self
                .world
                .accessibility(node)
                .is_some_and(|state| state.disabled)
        {
            return None;
        }
        let bounds = self.world.component_content_box(node)?;
        let (lx, ly) = self.world.pointer_layout_position(node, x, y)?;
        if let Some(entity) = self.view_entity::<NativeMarkdown>(node) {
            let geometry = self
                .read(entity, |view| {
                    self.world.markdown_layout(node, view.blocks(), bounds)
                })
                .ok()?;
            if let Some(block_index) = geometry.diagram_block_at(lx, ly)
                && let Some(placement) = geometry
                    .blocks
                    .get(block_index)
                    .and_then(|block| block.diagram_placement())
            {
                return Some(if placement.scale < 1.0 {
                    nana_ui_input::CursorIcon::ZoomIn
                } else {
                    nana_ui_input::CursorIcon::Pointer
                });
            }
            if geometry.link_at(lx, ly) {
                return Some(nana_ui_input::CursorIcon::Pointer);
            }
            return None;
        }
        if let Some(entity) = self.view_entity::<SelectableRichText>(node) {
            let geometry = self
                .read(entity, |view| {
                    self.world.selectable_rich_text_layout(node, view, bounds)
                })
                .ok()?;
            if geometry.link_at(lx, ly) {
                return Some(nana_ui_input::CursorIcon::Pointer);
            }
        }
        None
    }

    pub fn begin_rich_text_pointer(
        &mut self,
        document: DocumentId,
        pointer: u64,
        target: StableNodeId,
        x: f32,
        y: f32,
    ) -> Result<bool, FrameworkError> {
        if self.world.document_of(target) != Some(document)
            || !self.world.is_mounted(target)
            || self
                .world
                .accessibility(target)
                .is_some_and(|state| state.disabled)
        {
            return Ok(false);
        }
        self.end_rich_text_pointer(document, pointer, x, y, true)?;
        let handled = self.rich_text_pointer(target, x, y, RichPointerPhase::Down)?;
        if handled {
            let mut queue = MutationQueue::new();
            queue.capture_pointer(pointer, target);
            self.commit_mutations(queue)?;
            self.component_lifecycle
                .table_mut::<super::PointerNodeTable<super::RichTextPressTag>>()
                .insert((document, pointer), target);
            self.begin_active_drag(document, pointer, target, &RICH_TEXT_DRAG_OPS);
        }
        Ok(handled)
    }

    pub fn update_rich_text_pointer(
        &mut self,
        document: DocumentId,
        pointer: u64,
        x: f32,
        y: f32,
    ) -> Result<bool, FrameworkError> {
        let Some(target) = self
            .component_lifecycle
            .table::<super::PointerNodeTable<super::RichTextPressTag>>()
            .and_then(|table| table.get(&(document, pointer)))
            .copied()
        else {
            return Ok(false);
        };
        if self.world.pointer_capture(document, pointer) != Some(target)
            || self
                .world
                .accessibility(target)
                .is_some_and(|state| state.disabled)
        {
            return self.end_rich_text_pointer(document, pointer, x, y, true);
        }
        self.rich_text_pointer(target, x, y, RichPointerPhase::Move)
    }

    pub fn end_rich_text_pointer(
        &mut self,
        document: DocumentId,
        pointer: u64,
        x: f32,
        y: f32,
        cancelled: bool,
    ) -> Result<bool, FrameworkError> {
        let Some(target) = self
            .component_lifecycle
            .table_mut::<super::PointerNodeTable<super::RichTextPressTag>>()
            .remove(&(document, pointer))
        else {
            return Ok(false);
        };
        self.clear_active_drag(document, pointer, target);
        let cancelled = cancelled
            || self.world.pointer_capture(document, pointer) != Some(target)
            || !self.world.is_mounted(target)
            || !x.is_finite()
            || !y.is_finite()
            || self
                .world
                .accessibility(target)
                .is_some_and(|state| state.disabled);
        if self.world.node(target).is_none() {
            return Ok(false);
        }
        if self.world.pointer_capture(document, pointer) == Some(target) {
            let mut queue = MutationQueue::new();
            queue.release_pointer(pointer, target);
            self.commit_mutations(queue)?;
        }
        self.rich_text_pointer(
            target,
            x,
            y,
            if cancelled {
                RichPointerPhase::Cancel
            } else {
                RichPointerPhase::Up
            },
        )
    }

    fn rich_text_pointer(
        &mut self,
        target: StableNodeId,
        x: f32,
        y: f32,
        phase: RichPointerPhase,
    ) -> Result<bool, FrameworkError> {
        if matches!(phase, RichPointerPhase::Cancel) {
            if let Some(entity) = self.view_entity::<NativeMarkdown>(target) {
                self.update_component(entity, |view, _| view.clear_selection())?;
                return Ok(true);
            }
            if let Some(entity) = self.view_entity::<SelectableRichText>(target) {
                self.update_component(entity, |view, _| view.clear_selection())?;
                return Ok(true);
            }
            return Ok(false);
        }
        let Some(bounds) = self.world.component_content_box(target) else {
            return Ok(false);
        };
        let Some((x, y)) = self.world.pointer_layout_position(target, x, y) else {
            return Ok(false);
        };
        if let Some(entity) = self.view_entity::<NativeMarkdown>(target) {
            let geometry = self.read(entity, |view| {
                self.world.markdown_layout(target, view.blocks(), bounds)
            })?;
            self.update_component(entity, |view, cx| match phase {
                RichPointerPhase::Down => {
                    view.pointer_down_with_geometry(x, y, &geometry);
                }
                RichPointerPhase::Move => {
                    if view.pointer_move_with_geometry(x, y, &geometry) {
                        cx.emit(RichTextEvent::SelectionChanged(view.selection_snapshot()));
                    }
                }
                RichPointerPhase::Up => {
                    if let Some(event) = view.pointer_up_with_geometry(x, y, &geometry) {
                        cx.emit(event);
                    }
                }
                RichPointerPhase::Cancel => {
                    view.clear_selection();
                }
            })?;
            return Ok(true);
        }
        if let Some(entity) = self.view_entity::<SelectableRichText>(target) {
            let geometry = self.read(entity, |view| {
                self.world.selectable_rich_text_layout(target, view, bounds)
            })?;
            self.update_component(entity, |view, cx| match phase {
                RichPointerPhase::Down => {
                    view.pointer_down_with_geometry(x, y, &geometry);
                }
                RichPointerPhase::Move => {
                    if view.pointer_move_with_geometry(x, y, &geometry) {
                        cx.emit(RichTextEvent::SelectionChanged(view.selection_snapshot()));
                    }
                }
                RichPointerPhase::Up => {
                    if let Some(event) = view.pointer_up_with_geometry(x, y, &geometry) {
                        cx.emit(event);
                    }
                }
                RichPointerPhase::Cancel => {
                    view.clear_selection();
                }
            })?;
            return Ok(true);
        }
        Ok(false)
    }
}

#[derive(Clone, Copy)]
enum RichPointerPhase {
    Down,
    Move,
    Up,
    Cancel,
}
