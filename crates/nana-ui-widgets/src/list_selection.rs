//! Selection requests and keyboard navigation for [`nana_ui_runtime::List`] and
//! [`crate::view::each_virtual`].
//!
//! Like [`nana_ui_runtime::Table`] and [`crate::TreeView`], a `List` owns neither its
//! data nor its selection: it emits [`ListSelectionRequested`] when an item
//! is pressed or a selection key is pressed while focus is inside the list, and
//! the application applies the gesture to its [`nana_ui_core::SelectionState`].
//!
//! Only lists that opt in — by setting [`nana_ui_runtime::List::multiselectable`] or
//! registering a [`ListSelectionRequested`] listener — handle selection
//! presses and keys, leaving plain lists and [`crate::RovingFocusGroup`]
//! navigation untouched.

/// A press on a list item or a selection key while focus is inside a
/// selection-active [`nana_ui_runtime::List`] asked for the selection to change.
///
/// For keyboard navigation (`ArrowUp` / `ArrowDown` / `Home` / `End` /
/// `PageUp` / `PageDown`, with or without `Shift` / `Ctrl`), [`ListSelectionRequested::step`]
/// carries the [`nana_ui_core::SelectionStep`] so virtualized lists can navigate to offscreen
/// keys via [`nana_ui_core::SelectionState::navigate`].
pub use nana_ui_runtime::ListSelectionRequested;

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use nana_ui_core::{SelectionState, keyed_order};
    use nana_ui_input::{
        InputModifiers, InputPayload, KeyInput, KeyState, LogicalKey, PhysicalKey, PointerInput,
        PointerPhase,
    };

    use super::ListSelectionRequested;
    use nana_ui_runtime::{
        AccessibilityRole, AppContext, DocumentId, Entity, HeadlessInput, LayoutViewport, List,
        ListItem,
    };

    const WIDTH: f32 = 320.0;
    const HEIGHT: f32 = 240.0;

    fn document() -> DocumentId {
        DocumentId::new(1).unwrap()
    }

    fn pointer(phase: PointerPhase, (x, y): (f32, f32), modifiers: InputModifiers) -> InputPayload {
        InputPayload::Pointer(PointerInput {
            modifiers,
            ..PointerInput::mouse(phase, x, y)
        })
    }

    fn key(name: &'static str, modifiers: InputModifiers) -> InputPayload {
        InputPayload::Key(KeyInput {
            physical: PhysicalKey(name.into()),
            logical: LogicalKey(name.into()),
            state: KeyState::Pressed,
            repeat: false,
            modifiers,
        })
    }

    const CTRL: InputModifiers = InputModifiers {
        control: true,
        ..InputModifiers::empty()
    };
    const SHIFT: InputModifiers = InputModifiers {
        shift: true,
        ..InputModifiers::empty()
    };
    const CTRL_SHIFT: InputModifiers = InputModifiers {
        control: true,
        shift: true,
        ..InputModifiers::empty()
    };

    /// The runtime's list selection stops at a tree by this id.
    #[test]
    fn the_tree_keeps_the_type_id_list_selection_stops_at() {
        use nana_ui_runtime::ComponentView;
        assert_eq!(crate::TreeView::TYPE_ID, Some("nana.tree-view"));
    }

    #[derive(Clone)]
    struct RowData {
        id: &'static str,
        label: &'static str,
        disabled: bool,
    }

    struct PlainListFixture {
        cx: AppContext,
        list: Entity<List>,
        rows: Vec<(RowData, Entity<ListItem>)>,
        selection: SelectionState<&'static str>,
        heard: Arc<Mutex<Vec<ListSelectionRequested>>>,
    }

    impl PlainListFixture {
        fn new() -> Self {
            let mut cx = AppContext::new();
            crate::register_builtins(&mut cx);
            let data = vec![
                RowData {
                    id: "a",
                    label: "Alpha",
                    disabled: false,
                },
                RowData {
                    id: "b",
                    label: "Beta",
                    disabled: false,
                },
                RowData {
                    id: "c",
                    label: "Gamma (disabled)",
                    disabled: true,
                },
                RowData {
                    id: "d",
                    label: "Delta",
                    disabled: false,
                },
                RowData {
                    id: "e",
                    label: "Epsilon",
                    disabled: false,
                },
            ];
            let list = cx
                .create_component(document(), List::new().label("Items").multiselectable(true))
                .unwrap();
            let mut rows = Vec::new();
            for row in data {
                let item = cx
                    .create_component(document(), ListItem::new(row.label).disabled(row.disabled))
                    .unwrap();
                cx.append_child(list, item).unwrap();
                rows.push((row, item));
            }
            let heard = Arc::new(Mutex::new(Vec::new()));
            let sink = Arc::clone(&heard);
            cx.on(list, move |_, event: &ListSelectionRequested, _| {
                sink.lock().unwrap().push(*event);
            })
            .unwrap();
            let mut fixture = Self {
                cx,
                list,
                rows,
                selection: SelectionState::multiple(),
                heard,
            };
            fixture.relayout();
            fixture
        }

        fn relayout(&mut self) {
            let work = self.cx.take_system_work();
            self.cx.resolve_styles(&work.style).unwrap();
            self.cx
                .layout_document(document(), LayoutViewport::new(WIDTH, HEIGHT))
                .unwrap();
            self.cx.rebuild_hit_test(document());
        }

        fn drain(&mut self) {
            let data = self
                .rows
                .iter()
                .map(|(row, _)| row.clone())
                .collect::<Vec<_>>();
            let order = keyed_order(&data, |r| r.id).selectable(|r| !r.disabled);
            for event in std::mem::take(&mut *self.heard.lock().unwrap()) {
                let Some(key) = self
                    .rows
                    .iter()
                    .find_map(|(r, entity)| (entity.stable_id() == event.item).then_some(r.id))
                else {
                    continue;
                };
                if let (Some(step), nana_ui_core::SelectionGesture::Move(mods)) =
                    (event.step, event.gesture)
                {
                    if self.selection.current().is_none()
                        && !matches!(
                            step,
                            nana_ui_core::SelectionStep::First | nana_ui_core::SelectionStep::Last
                        )
                    {
                        self.selection.set_current(key);
                    }
                    self.selection.navigate(step, mods, &order);
                } else {
                    self.selection.apply(event.gesture, key, &order);
                }
            }
            for (row, entity) in &self.rows {
                let selected = self.selection.is_selected(&row.id);
                if self.cx.read(*entity, |item| item.selected).unwrap() != selected {
                    self.cx
                        .update_component(*entity, |item, _| item.selected = selected)
                        .unwrap();
                }
            }
            self.relayout();
        }

        fn selected_ids(&self) -> Vec<&'static str> {
            let keys = self.rows.iter().map(|(r, _)| r.id).collect::<Vec<_>>();
            self.selection.selected_in(&keys)
        }
    }

    #[test]
    fn list_pointer_and_keyboard_selection_share_selection_state_contract() {
        let mut f = PlainListFixture::new();
        let mut input = HeadlessInput::bind(&mut f.cx, document());
        let center = |f: &PlainListFixture, idx: usize| {
            let b = nana_ui_runtime::__framework::world_component_layout_box(
                f.cx.world(),
                f.rows[idx].1.stable_id(),
            )
            .unwrap();
            (b.x + b.width / 2.0, b.y + b.height / 2.0)
        };

        // Click row 0 ("a")
        let p0 = center(&f, 0);
        input
            .route(
                &mut f.cx,
                pointer(PointerPhase::Down, p0, InputModifiers::empty()),
            )
            .unwrap();
        input
            .route(
                &mut f.cx,
                pointer(PointerPhase::Up, p0, InputModifiers::empty()),
            )
            .unwrap();
        f.drain();
        assert_eq!(f.selected_ids(), ["a"]);

        // Shift+click row 3 ("d") -> skips disabled "c"
        let p3 = center(&f, 3);
        input
            .route(&mut f.cx, pointer(PointerPhase::Down, p3, SHIFT))
            .unwrap();
        input
            .route(&mut f.cx, pointer(PointerPhase::Up, p3, SHIFT))
            .unwrap();
        f.drain();
        assert_eq!(f.selected_ids(), ["a", "b", "d"]);

        // Ctrl+click row 1 ("b") -> toggles off
        let p1 = center(&f, 1);
        input
            .route(&mut f.cx, pointer(PointerPhase::Down, p1, CTRL))
            .unwrap();
        input
            .route(&mut f.cx, pointer(PointerPhase::Up, p1, CTRL))
            .unwrap();
        f.drain();
        assert_eq!(f.selected_ids(), ["a", "d"]);

        // Keyboard: Ctrl+Shift+End extends additively from anchor "b" to "e"
        input.route(&mut f.cx, key("End", CTRL_SHIFT)).unwrap();
        f.drain();
        assert_eq!(f.selected_ids(), ["a", "b", "d", "e"]);

        // Ctrl+ArrowUp moves focus without selecting, Ctrl+Space toggles
        input.route(&mut f.cx, key("ArrowUp", CTRL)).unwrap();
        f.drain();
        assert_eq!(f.selected_ids(), ["a", "b", "d", "e"]);
        input.route(&mut f.cx, key(" ", CTRL)).unwrap();
        f.drain();
        assert_eq!(f.selected_ids(), ["a", "b", "e"]);

        // Ctrl+A selects all selectable items
        input.route(&mut f.cx, key("a", CTRL)).unwrap();
        f.drain();
        assert_eq!(f.selected_ids(), ["a", "b", "d", "e"]);

        // Accessibility reports multiselectable List and selected ListItems
        let spoken = f.cx.world().project_accessibility(document());
        let list_a11y = spoken
            .iter()
            .find(|node| node.id == f.list.stable_id())
            .unwrap();
        assert_eq!(list_a11y.role, AccessibilityRole::List);
        assert!(list_a11y.multiselectable);
        let item_a11y = spoken
            .iter()
            .find(|node| node.id == f.rows[0].1.stable_id())
            .unwrap();
        assert_eq!(item_a11y.selected, Some(true));
    }
}
