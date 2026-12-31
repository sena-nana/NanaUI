//! A segmented control as a view: its options are its children, each with
//! a bindable label, disabled and selected state and its own handler.
//!
//! ```ignore
//! widget(SegmentedControl::new().size(ControlSize::Small).fill(true)).children((
//!     segmented_option("面捕").selected(move || mode.get() == Mode::Face).on_select(face),
//!     segmented_option("鼠标").selected(move || mode.get() == Mode::Mouse).on_select(mouse),
//! ))
//! ```
//!
//! The control registers its option children and its selection itself
//! (`TypeBehavior::slot_assembler`), after it is built and whenever a binding
//! changes it or one of its options; a view never calls
//! [`AppContext::set_segmented_options`]. Hidden options (`.visible(false)`)
//! exit layout, hit-testing, keyboard roving focus, and AccessKit counts
//! automatically.
//!
//! [`AppContext::set_segmented_options`]: crate::AppContext::set_segmented_options

use std::sync::Arc;

use super::controls::StyledComponent;
use super::node::{El, widget};
use super::prop::{FieldWrite, IntoProp};
use crate::{NodeStyle, SegmentedControl, SegmentedOption, SegmentedOptionChosen};

/// An empty segmented control; give it [`segmented_option`] children.
#[track_caller]
pub fn segmented() -> El<SegmentedControl> {
    widget(SegmentedControl::new())
}

/// One option of a segmented control, labelled `label`.
#[track_caller]
pub fn segmented_option(label: impl IntoProp<Arc<str>>) -> El<SegmentedOption> {
    widget(SegmentedOption::new("")).label(label)
}

impl StyledComponent for SegmentedOption {
    fn node_style(&self) -> &NodeStyle {
        &self.style
    }

    fn node_style_mut(&mut self) -> &mut NodeStyle {
        &mut self.style
    }
}

impl StyledComponent for SegmentedControl {
    fn node_style(&self) -> &NodeStyle {
        &self.style
    }

    fn node_style_mut(&mut self) -> &mut NodeStyle {
        &mut self.style
    }
}

/// Bindable fields of [`SegmentedOption`].
#[allow(non_camel_case_types)]
#[doc(hidden)]
pub mod segmented_option {
    pub struct label;
    pub struct disabled;
    pub struct selected;
}

impl FieldWrite<SegmentedOption, Arc<str>> for segmented_option::label {
    const FIELD: &'static str = "SegmentedOption.label";

    fn write(target: &mut SegmentedOption, value: Arc<str>) {
        target.label = value;
    }

    fn differs(target: &SegmentedOption, value: &Arc<str>) -> bool {
        target.label != *value
    }
}

impl FieldWrite<SegmentedOption, bool> for segmented_option::disabled {
    const FIELD: &'static str = "SegmentedOption.disabled";

    fn write(target: &mut SegmentedOption, value: bool) {
        target.disabled = value;
    }

    fn differs(target: &SegmentedOption, value: &bool) -> bool {
        target.disabled != *value
    }
}

impl FieldWrite<SegmentedOption, bool> for segmented_option::selected {
    const FIELD: &'static str = "SegmentedOption.selected";

    fn write(target: &mut SegmentedOption, value: bool) {
        target.selected = value;
    }

    fn differs(target: &SegmentedOption, value: &bool) -> bool {
        target.selected != *value
    }
}

impl<K> El<SegmentedOption, K> {
    #[track_caller]
    pub fn label(self, value: impl IntoProp<Arc<str>>) -> Self {
        self.prop::<Arc<str>, segmented_option::label>(value)
    }

    #[track_caller]
    pub fn disabled(self, value: impl IntoProp<bool>) -> Self {
        self.prop::<bool, segmented_option::disabled>(value)
    }

    /// Whether this is the control's selection. The control follows it; a
    /// user's choice selects the option at once, and the binding restates
    /// what it says the next time it runs.
    #[track_caller]
    pub fn selected(self, value: impl IntoProp<bool>) -> Self {
        self.prop::<bool, segmented_option::selected>(value)
    }

    /// `handler` runs when the user chooses this option.
    pub fn on_select(self, mut handler: impl FnMut() + Send + 'static) -> Self {
        self.on(move |_: &SegmentedOptionChosen| handler())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::view::signal;
    use crate::{AppContext, DocumentId, Entity, StableNodeId, Stack};

    fn control_state(
        cx: &AppContext,
        id: StableNodeId,
    ) -> (Vec<StableNodeId>, Option<StableNodeId>) {
        cx.read(Entity::<SegmentedControl>::from_stable_id(id), |control| {
            (control.options.clone(), control.selected)
        })
        .unwrap()
    }

    /// Options and selection are data: the control registers its children
    /// and follows their `selected` flags, and each option runs its own
    /// handler when chosen.
    #[test]
    fn a_view_control_registers_its_options_and_follows_the_selection() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let root = cx.create_component(document, Stack::column(0.0)).unwrap();
        let mode = signal(0usize);
        let chosen = Arc::new(AtomicUsize::new(usize::MAX));
        let option = |index: usize, label: &'static str| {
            let chosen = Arc::clone(&chosen);
            segmented_option(label)
                .selected(move || mode.get() == index)
                .on_select(move || chosen.store(index, Ordering::SeqCst))
        };
        cx.mount_view(root.stable_id(), move || {
            segmented().children((option(0, "面捕"), option(1, "鼠标"), option(2, "手柄")))
        })
        .unwrap();
        cx.flush_reactive().unwrap();

        let control = cx.world().node(root.stable_id()).unwrap().children[0];
        let options = cx.world().node(control).unwrap().children.clone();
        assert_eq!(
            control_state(&cx, control),
            (options.clone(), Some(options[0]))
        );

        mode.set(2);
        cx.flush_reactive().unwrap();
        assert_eq!(control_state(&cx, control).1, Some(options[2]));

        assert!(cx.activate_node(options[1]).unwrap());
        assert_eq!(
            chosen.load(Ordering::SeqCst),
            1,
            "the chosen option's handler runs"
        );
        assert_eq!(control_state(&cx, control).1, Some(options[1]));

        // The application kept its own choice: the next run restates it.
        mode.set(0);
        cx.flush_reactive().unwrap();
        assert_eq!(control_state(&cx, control).1, Some(options[0]));
    }

    #[test]
    fn dynamic_visible_disabled_and_add_remove_reconcile_layout_radii_dividers_focus_and_accesskit()
    {
        use nana_ui_input::{InputModifiers, KeyInput, KeyState, LogicalKey, PhysicalKey};

        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        cx.set_theme_definition(&nana_ui_core::ThemeDefinition::NANA_DARK.with_segmented(
            nana_ui_core::SegmentedRecipe {
                fit: nana_ui_core::SegmentedFit::Flush,
                divider: nana_ui_core::SemanticColorMix::role(
                    nana_ui_core::SemanticColorRole::Border,
                ),
                divider_extent: 0.55,
                divide_selected: true,
                ..nana_ui_core::SegmentedRecipe::DEFAULT
            },
        ))
        .unwrap();
        let root = cx.create_component(document, Stack::column(0.0)).unwrap();
        let show_a = signal(true);
        let disable_c = signal(true);
        let show_d = signal(true);
        let selected_idx = signal(Some(0usize));
        let option = |index: usize,
                      label: &'static str,
                      vis: Option<crate::view::Signal<bool>>,
                      dis: Option<crate::view::Signal<bool>>| {
            let mut el =
                segmented_option(label).selected(move || selected_idx.get() == Some(index));
            if let Some(vis) = vis {
                el = el.visible(move || vis.get());
            }
            if let Some(dis) = dis {
                el = el.disabled(move || dis.get());
            }
            el
        };

        cx.mount_view(root.stable_id(), move || {
            segmented().children((
                option(0, "A", Some(show_a), None),
                option(1, "B", None, None),
                option(2, "C", None, Some(disable_c)),
                option(3, "D", Some(show_d), None),
            ))
        })
        .unwrap();
        cx.layout_document(document, crate::LayoutViewport::new(400.0, 120.0))
            .unwrap();

        let control = cx.world().node(root.stable_id()).unwrap().children[0];
        let opts = cx.world().node(control).unwrap().children.clone();
        assert_eq!(opts.len(), 4);

        let a11y_set = |cx: &AppContext, id: StableNodeId| {
            let state = cx.world().accessibility(id).unwrap();
            (state.position_in_set, state.set_size)
        };
        let radii = |cx: &AppContext, id: StableNodeId| {
            cx.world()
                .node_style(id)
                .unwrap()
                .layout
                .paint
                .border_radii
                .map(|r| {
                    r.map(|len| match len {
                        nana_ui_core::LengthSpec::Px(v) => v,
                        _ => -1.0,
                    })
                })
        };
        let divider_count = |cx: &AppContext, control: StableNodeId| {
            cx.world().widget_paint(control).map_or(0, |paint| {
                paint
                    .ops
                    .iter()
                    .filter(|op| matches!(op.op, crate::scene_contract::WidgetPaintOp::Quad(_)))
                    .count()
            })
        };

        // Initially all 4 visible: outer corners on [0] (left) and [3] (right), 3 dividers.
        assert_eq!(
            cx.read(Entity::<SegmentedControl>::from_stable_id(control), |c| {
                c.visible_options().to_vec()
            })
            .unwrap(),
            opts
        );
        assert_eq!(control_state(&cx, control).1, Some(opts[0]));
        assert_eq!(divider_count(&cx, control), 3);
        let r0 = radii(&cx, opts[0]).unwrap();
        assert!(r0[0] > 0.0 && r0[1] == 0.0 && r0[2] == 0.0 && r0[3] > 0.0);
        assert_eq!(radii(&cx, opts[1]), Some([0.0; 4]));
        let r3 = radii(&cx, opts[3]).unwrap();
        assert!(r3[0] == 0.0 && r3[1] > 0.0 && r3[2] > 0.0 && r3[3] == 0.0);
        assert_eq!(a11y_set(&cx, opts[0]), (Some(1), Some(4)));
        assert_eq!(a11y_set(&cx, opts[3]), (Some(4), Some(4)));
        let b1_initial = cx.world().layout_box(opts[1]).unwrap();
        assert!(b1_initial.x > 0.0);

        // Hide selected option [0]: degrades selection cleanly, moves left radius to [1],
        // excludes [0] from layout/hit-test/focus/AccessKit, drops divider before [1].
        let _ = cx.world_mut().take_system_work();
        show_a.set(false);
        cx.flush_reactive().unwrap();
        let work = cx.world_mut().take_system_work();
        cx.layout_document_with_frontier(
            document,
            crate::LayoutViewport::new(400.0, 120.0),
            &work.layout_frontier_seeds,
        )
        .unwrap();
        cx.rebuild_hit_test(document);
        assert_eq!(control_state(&cx, control).1, None);
        assert_eq!(
            cx.read(Entity::<SegmentedControl>::from_stable_id(control), |c| {
                c.visible_options().to_vec()
            })
            .unwrap(),
            vec![opts[1], opts[2], opts[3]]
        );
        assert_eq!(divider_count(&cx, control), 2);
        let b_hidden = cx.world().layout_box(opts[0]).unwrap();
        assert_eq!((b_hidden.width, b_hidden.height), (0.0, 0.0));
        let st_hidden = cx.world().node_style(opts[0]).unwrap();
        assert!(st_hidden.layout.hidden);
        assert!(st_hidden.layout.omits_box());
        let interaction_hidden = cx.world().interaction(opts[0]).unwrap();
        assert!(!interaction_hidden.pointer_events && !interaction_hidden.focusable);
        let b1 = cx.world().layout_box(opts[1]).unwrap();
        assert!(
            b1.x < b1_initial.x,
            "hidden option [0] must yield its horizontal space"
        );
        assert_eq!(
            cx.pointer_target(document, b1.x + b1.width * 0.5, b1.y + b1.height * 0.5),
            Some(opts[1])
        );
        let r1_after = radii(&cx, opts[1]).unwrap();
        assert!(r1_after[0] > 0.0 && r1_after[1] == 0.0 && r1_after[2] == 0.0 && r1_after[3] > 0.0);
        assert_eq!(a11y_set(&cx, opts[0]), (None, None));
        assert_eq!(a11y_set(&cx, opts[1]), (Some(1), Some(3)));
        assert_eq!(a11y_set(&cx, opts[3]), (Some(3), Some(3)));

        // Roving focus from [1] skips disabled [2] to [3], and wraps back across hidden [0] to [1].
        cx.focus_node(document, opts[1]).unwrap();
        let mut input = crate::HeadlessInput::bind(&mut cx, document);
        let arrow = |name: &'static str| KeyInput {
            physical: PhysicalKey(name.into()),
            logical: LogicalKey(name.into()),
            state: KeyState::Pressed,
            repeat: false,
            modifiers: InputModifiers::empty(),
        };
        input
            .press(&mut cx, arrow("ArrowRight"), None, None)
            .unwrap();
        assert_eq!(cx.world().focused(document), Some(opts[3]));
        input
            .press(&mut cx, arrow("ArrowRight"), None, None)
            .unwrap();
        assert_eq!(cx.world().focused(document), Some(opts[1]));

        // Hide [3] too: outer right radius moves to [2], dividers drop to 1.
        show_d.set(false);
        cx.flush_reactive().unwrap();
        cx.layout_document(document, crate::LayoutViewport::new(400.0, 120.0))
            .unwrap();
        assert_eq!(divider_count(&cx, control), 1);
        let r2_last = radii(&cx, opts[2]).unwrap();
        assert!(r2_last[0] == 0.0 && r2_last[1] > 0.0 && r2_last[2] > 0.0 && r2_last[3] == 0.0);
        assert_eq!(a11y_set(&cx, opts[2]), (Some(2), Some(2)));

        // Re-showing [0] while selected_idx still points to 0 restores selection and corners cleanly.
        show_a.set(true);
        cx.flush_reactive().unwrap();
        cx.layout_document(document, crate::LayoutViewport::new(400.0, 120.0))
            .unwrap();
        assert_eq!(control_state(&cx, control).1, Some(opts[0]));
        assert_eq!(radii(&cx, opts[1]), Some([0.0; 4]));
        assert_eq!(a11y_set(&cx, opts[0]), (Some(1), Some(3)));

        // Dynamic add/remove via set_segmented_options shrinks/grows visible options & radii cleanly.
        cx.set_segmented_options(
            Entity::<SegmentedControl>::from_stable_id(control),
            vec![
                Entity::<SegmentedOption>::from_stable_id(opts[1]),
                Entity::<SegmentedOption>::from_stable_id(opts[2]),
            ],
            Some(Entity::<SegmentedOption>::from_stable_id(opts[1])),
        )
        .unwrap();
        cx.layout_document(document, crate::LayoutViewport::new(400.0, 120.0))
            .unwrap();
        assert_eq!(divider_count(&cx, control), 1);
        assert_eq!(a11y_set(&cx, opts[1]), (Some(1), Some(2)));
        assert_eq!(a11y_set(&cx, opts[2]), (Some(2), Some(2)));
    }
}
