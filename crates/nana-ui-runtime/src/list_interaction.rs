//! Selection requests and keyboard navigation of a [`List`].
//!
//! Like [`crate::Table`], a `List` owns neither its data nor its selection: it
//! emits [`ListSelectionRequested`] when an item is pressed or a selection key
//! is pressed while focus is inside the list, and the application applies the
//! gesture to its [`nana_ui_core::SelectionState`].
//!
//! Only lists that opt in (by setting [`List::multiselectable`] or registering
//! a [`ListSelectionRequested`] listener) handle selection presses and keys;
//! plain lists and roving focus navigation are left untouched.
//!
//! `List` installs this with its first node, so a program without lists links
//! none of it.

use nana_ui_core::{SelectionGesture, SelectionModifiers, SelectionStep};
use nana_ui_input::InputModifiers;

use crate::framework::hooks::{CapabilityRegistry, CollectionNavOps};
use crate::table_interaction::selection_modifiers;
use crate::{
    AppContext, DocumentId, Entity, FrameworkError, InteractiveCard, List, ListItem,
    ListSelectionRequested, NodePointer, NodePointerHooks, StableNodeId,
};

pub(crate) fn install_list_capabilities(caps: &mut CapabilityRegistry) {
    caps.add_collection_nav(&LIST_COLLECTION_NAV);
    caps.add_pointer_hooks::<ListItem>(&LIST_ITEM_POINTER);
    caps.add_press_listener(pointer_press);
}

/// Whether `id` is a tree, which keeps its own selection. The component lives
/// in `nana-ui-widgets`, so it is known here by its type id.
fn is_tree(cx: &AppContext, id: StableNodeId) -> bool {
    cx.world()
        .component_type(id)
        .is_some_and(|component| component.as_str() == "nana.tree-view")
}

/// Items a Page Up / Page Down steps by in a plain [`List`], matching the
/// data table's page step.
const LIST_PAGE_ITEMS: usize = 10;

static LIST_COLLECTION_NAV: CollectionNavOps = CollectionNavOps {
    // After the table: a list inside a table cell leaves plain navigation
    // to the table, whichever of the two was created first.
    rank: 3,
    fallback_on_plain_navigation: true,
    navigate: None,
    selection_key: Some(selection_key),
};

const LIST_ITEM_POINTER: NodePointerHooks<ListItem> = NodePointerHooks {
    moved: |_, _, _| Ok(false),
    left: |_, _| Ok(()),
    pressed: list_item_pressed,
    released: |_, _, _| Ok(false),
    wheel: |_, _, _| Ok(false),
};

fn list_item_pressed(
    cx: &mut AppContext,
    item: Entity<ListItem>,
    pointer: NodePointer,
) -> Result<bool, FrameworkError> {
    if pointer.button != 0 {
        return Ok(false);
    }
    if cx.read(item, |i| i.disabled || i.read_only)? {
        return Ok(false);
    }
    let Some(list) = enclosing_selection_list(cx, item.stable_id()) else {
        return Ok(false);
    };
    let gesture = SelectionGesture::Press(selection_modifiers(pointer.modifiers));
    cx.update_component(list, |_, view| {
        view.emit(ListSelectionRequested {
            item: item.stable_id(),
            gesture,
            step: None,
        });
    })?;
    // Keep normal focus + Activate delivery intact.
    Ok(false)
}

fn is_selection_active_list(cx: &AppContext, list: Entity<List>) -> bool {
    cx.read(list, |l| l.multiselectable).is_ok_and(|multi| {
        multi || cx.has_event_listener::<ListSelectionRequested>(list.stable_id())
    })
}

/// Nearest enclosing [`List`] above `node` that opted into selection. Stops
/// if an enclosing `Table` or `TreeView` is met first.
fn enclosing_selection_list(cx: &AppContext, node: StableNodeId) -> Option<Entity<List>> {
    let mut current = cx.world().parent_id(node);
    while let Some(id) = current {
        if let Some(list) = cx.view_entity::<List>(id) {
            return is_selection_active_list(cx, list).then_some(list);
        }
        if cx.view_entity::<crate::Table>(id).is_some() || is_tree(cx, id) {
            return None;
        }
        current = cx.world().parent_id(id);
    }
    None
}

fn is_selectable_node_marker(cx: &AppContext, id: StableNodeId) -> bool {
    cx.view_entity::<ListItem>(id).is_some()
        || cx.view_entity::<InteractiveCard>(id).is_some()
        || cx.world().selected_override(id).is_some()
}

/// Find the selection-active [`List`] enclosing `target` and the item node
/// representing the row/card under it, or `None` when `target` is a nested
/// interactive control inside another selectable item.
fn enclosing_list_and_item(
    cx: &AppContext,
    target: StableNodeId,
    from_pointer: bool,
) -> Option<(Entity<List>, StableNodeId)> {
    let mut marker = is_selectable_node_marker(cx, target).then_some(target);
    let mut last_under_list = target;
    let mut current = cx.world().parent_id(target);
    while let Some(id) = current {
        if let Some(list) = cx.view_entity::<List>(id) {
            if !is_selection_active_list(cx, list) {
                return None;
            }
            if from_pointer && marker.is_some_and(|m| m != target) {
                // Pointer landed on a nested control (e.g. a delete button)
                // inside an already-selectable item: leave row selection alone.
                return None;
            }
            let item = marker.unwrap_or_else(|| {
                if cx.world().is_virtual_list(list.stable_id()) {
                    target
                } else {
                    last_under_list
                }
            });
            return Some((list, item));
        }
        if cx.view_entity::<crate::Table>(id).is_some() || is_tree(cx, id) {
            return None;
        }
        if marker.is_none() && is_selectable_node_marker(cx, id) {
            marker = Some(id);
        }
        last_under_list = id;
        current = cx.world().parent_id(id);
    }
    None
}

fn is_list_item_enabled(cx: &AppContext, document: DocumentId, id: StableNodeId) -> bool {
    let Some(node) = cx.world().node(id) else {
        return false;
    };
    if node.document != document
        || !cx.world().is_mounted(id)
        || cx.world().motion_blocks_input(id)
        || !cx.world().is_overlay_reachable(id)
    {
        return false;
    }
    if cx
        .world()
        .accessibility(id)
        .is_some_and(|state| state.disabled || state.display_only)
    {
        return false;
    }
    cx.world()
        .interaction(id)
        .is_some_and(|interaction| interaction.focusable)
        && cx.sequential_focus_candidate(document, id)
}

/// Mounted focusable item roots under a plain [`List`], in document order.
fn mounted_list_items(
    cx: &AppContext,
    document: DocumentId,
    list_id: StableNodeId,
) -> Vec<StableNodeId> {
    let mut items = Vec::new();
    let Some(root) = cx.world().node(list_id) else {
        return items;
    };
    let mut stack: Vec<StableNodeId> = root.children.iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        if is_list_item_enabled(cx, document, id) {
            items.push(id);
            continue;
        }
        if is_selectable_node_marker(cx, id) {
            // A disabled selectable item stays unselectable and is skipped.
            continue;
        }
        if let Some(node) = cx.world().node(id) {
            stack.extend(node.children.iter().rev().copied());
        }
    }
    items
}

fn step_in_mounted(
    items: &[StableNodeId],
    from: Option<usize>,
    step: SelectionStep,
) -> Option<usize> {
    let len = items.len();
    if len == 0 {
        return None;
    }
    let target = match (step, from) {
        (SelectionStep::First, _) => Some(0),
        (SelectionStep::Last, _) => Some(len - 1),
        (SelectionStep::Next | SelectionStep::Forward(_), None) => Some(0),
        (SelectionStep::Previous | SelectionStep::Backward(_), None) => Some(len - 1),
        (SelectionStep::Next, Some(from)) => (from + 1 < len).then_some(from + 1),
        (SelectionStep::Previous, Some(from)) => from.checked_sub(1),
        (SelectionStep::Forward(count), Some(from)) => {
            let next = from.saturating_add(count.max(1)).min(len - 1);
            (next > from).then_some(next)
        }
        (SelectionStep::Backward(count), Some(from)) => {
            let prev = from.saturating_sub(count.max(1));
            (prev < from).then_some(prev)
        }
    }?;
    (from != Some(target)).then_some(target)
}

fn pointer_press(
    cx: &mut AppContext,
    target: StableNodeId,
    modifiers: InputModifiers,
) -> Result<bool, FrameworkError> {
    if cx.view_entity::<ListItem>(target).is_some() {
        return Ok(false);
    }
    let Some((list, item)) = enclosing_list_and_item(cx, target, true) else {
        return Ok(false);
    };
    if cx
        .world()
        .accessibility(item)
        .is_some_and(|state| state.disabled || state.display_only)
    {
        return Ok(false);
    }
    let gesture = SelectionGesture::Press(selection_modifiers(modifiers));
    cx.update_component(list, |_, view| {
        view.emit(ListSelectionRequested {
            item,
            gesture,
            step: None,
        });
    })?;
    Ok(false)
}

fn selection_key(
    cx: &mut AppContext,
    document: DocumentId,
    key: &str,
    modifiers: SelectionModifiers,
) -> Result<bool, FrameworkError> {
    let Some(focused) = cx.world().focused(document) else {
        return Ok(false);
    };
    if cx.world().text_input(focused).is_some() {
        return Ok(false);
    }
    let Some((list, item)) = enclosing_list_and_item(cx, focused, false) else {
        return Ok(false);
    };
    let cols = cx.read(list, |l| l.grid_columns.max(1)).unwrap_or(1);
    if modifiers.toggle && !modifiers.extend {
        match key {
            " " | "Space" => {
                cx.update_component(list, |_, view| {
                    view.emit(ListSelectionRequested {
                        item,
                        gesture: SelectionGesture::Toggle,
                        step: None,
                    });
                })?;
                return Ok(true);
            }
            _ if key.eq_ignore_ascii_case("a") => {
                cx.update_component(list, |_, view| {
                    view.emit(ListSelectionRequested {
                        item,
                        gesture: SelectionGesture::SelectAll,
                        step: None,
                    });
                })?;
                return Ok(true);
            }
            _ => {}
        }
    }
    let step = match key {
        "ArrowUp" => Some(if cols > 1 {
            SelectionStep::Backward(cols)
        } else {
            SelectionStep::Previous
        }),
        "ArrowDown" => Some(if cols > 1 {
            SelectionStep::Forward(cols)
        } else {
            SelectionStep::Next
        }),
        "ArrowLeft" if cols > 1 => Some(SelectionStep::Previous),
        "ArrowRight" if cols > 1 => Some(SelectionStep::Next),
        "Home" => Some(SelectionStep::First),
        "End" => Some(SelectionStep::Last),
        "PageUp" => Some(SelectionStep::Backward(LIST_PAGE_ITEMS * cols)),
        "PageDown" => Some(SelectionStep::Forward(LIST_PAGE_ITEMS * cols)),
        _ => None,
    };
    let Some(step) = step else {
        return Ok(false);
    };
    if cx.world().is_virtual_list(list.stable_id()) {
        cx.update_component(list, |_, view| {
            view.emit(ListSelectionRequested {
                item,
                gesture: SelectionGesture::Move(modifiers),
                step: Some(step),
            });
        })?;
        return Ok(true);
    }
    let items = mounted_list_items(cx, document, list.stable_id());
    let from = items.iter().position(|&id| id == item);
    let Some(target_idx) = step_in_mounted(&items, from, step) else {
        return Ok(false);
    };
    let target = items[target_idx];
    cx.focus_node(document, target)?;
    cx.update_component(list, |_, view| {
        view.emit(ListSelectionRequested {
            item: target,
            gesture: SelectionGesture::Move(modifiers),
            step: Some(step),
        });
    })?;
    Ok(true)
}
