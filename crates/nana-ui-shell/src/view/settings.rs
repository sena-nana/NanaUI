//! A settings row as a view: its label, hint and grouping are bindable, and
//! its control is a slot.
//!
//! ```ignore
//! settings_row("Mipmap")
//!     .hint("远处贴图用更小的层级")
//!     .divided(true)
//!     .control(switch("").checked(mipmaps).on_change(|e| set_mipmaps(e.checked)))
//! ```
//!
//! Where the hint goes (`.hint_placement`) is usually left to the row's
//! group or card ([`crate::HintPlacement`]); `.notice` puts a line under
//! the row, Warning by default, Danger with `.notice_tone`.
//!
//! The row builds its copy (label over hint) and orders its children itself
//! (`TypeBehavior::slot_assembler`), as [`SettingsRow::mount_leaf`]
//! does for a row built by hand; a view never calls [`SettingsRow::assemble`].

use std::sync::Arc;

use nana_ui_runtime::NodeStyle;
use nana_ui_runtime::view::{El, FieldWrite, IntoProp, IntoView, StyledComponent, widget};

use crate::{
    CollapsibleHeaderChrome, DisclosurePlacement, HintPlacement, SettingsCollapsibleCard,
    SettingsPage, SettingsRow,
};

/// A row labelled `label`, laid out as the rows the framework assembles:
/// its control goes under its copy once the row is narrower than they fit.
#[track_caller]
pub fn settings_row(label: impl IntoProp<Arc<str>>) -> El<SettingsRow> {
    widget(SettingsRow::new("").stack_below(crate::settings::ASSEMBLED_ROW_STACK_BELOW))
        .label(label)
}

impl StyledComponent for SettingsRow {
    fn node_style(&self) -> &NodeStyle {
        &self.style
    }

    fn node_style_mut(&mut self) -> &mut NodeStyle {
        &mut self.style
    }
}

/// Bindable fields of [`SettingsRow`].
#[allow(non_camel_case_types)]
#[doc(hidden)]
pub mod settings_row {
    pub struct label;
    pub struct hint;
    pub struct hint_is_path;
    pub struct hint_placement;
    pub struct error;
    pub struct notice;
    pub struct notice_tone;
    pub struct divided;
    pub struct stacked;
    pub struct auto_stack;
    pub struct first_in_group;
    pub struct last_in_group;
    pub struct label_column;
    pub struct label_colors;
}

macro_rules! row_fields {
    ($($field:ident: $ty:ty),* $(,)?) => {
        $(
            impl FieldWrite<SettingsRow, $ty> for settings_row::$field {
                const FIELD: &'static str = concat!("SettingsRow.", stringify!($field));

                fn write(target: &mut SettingsRow, value: $ty) {
                    target.$field = value;
                }

                fn differs(target: &SettingsRow, value: &$ty) -> bool {
                    target.$field != *value
                }
            }
        )*

        pub trait SettingsRowElExt<K>: Sized {
            $(
                fn $field(self, value: impl IntoProp<$ty>) -> Self;
            )*
            /// Indent this row by `level` hierarchy steps (`SpacingStep::Xl` per step).
            fn indent(self, level: u8) -> Self;
            /// The row's control: built before the row, placed after its copy.
            fn control(self, view: impl IntoView) -> Self;
            /// A mark immediately after the label, before a help button or
            /// [`Self::label_accessory`], such as a category seal: it keeps its width
            /// and the label elides first.
            fn label_mark(self, view: impl IntoView) -> Self;
            /// Something after the label (and any help button), on its line, such as a
            /// status pill: it keeps its width and the label elides first. The row's
            /// name is still its label; the accessory is read as itself.
            fn label_accessory(self, view: impl IntoView) -> Self;
            /// Something after the control, on its line, such as the row's own
            /// actions: it keeps its width and the control gives way.
            fn trailing(self, view: impl IntoView) -> Self;
        }

        impl<K> SettingsRowElExt<K> for El<SettingsRow, K> {
            $(
                #[track_caller]
                fn $field(self, value: impl IntoProp<$ty>) -> Self {
                    self.prop::<$ty, settings_row::$field>(value)
                }
            )*

            #[track_caller]
            fn indent(self, level: u8) -> Self {
                self.prop::<u32, IndentField>(u32::from(level))
            }

            fn control(self, view: impl IntoView) -> Self {
                self.slot(view, SettingsRow::control_child)
            }

            fn label_mark(self, view: impl IntoView) -> Self {
                self.slot(view, SettingsRow::label_mark)
            }

            fn label_accessory(self, view: impl IntoView) -> Self {
                self.slot(view, SettingsRow::label_accessory)
            }

            fn trailing(self, view: impl IntoView) -> Self {
                self.slot(view, SettingsRow::trailing_child)
            }
        }
    };
}

row_fields! {
    label: Arc<str>,
    hint: Option<Arc<str>>,
    hint_is_path: bool,
    hint_placement: Option<HintPlacement>,
    error: Option<Arc<str>>,
    notice: Option<Arc<str>>,
    notice_tone: nana_ui_core::ValidationIntent,
    divided: bool,
    stacked: bool,
    auto_stack: bool,
    first_in_group: bool,
    last_in_group: bool,
    label_column: Option<f32>,
    label_colors: Option<Arc<nana_ui_core::ColorOverrides>>,
}

struct IndentField;

impl FieldWrite<SettingsRow, u32> for IndentField {
    const FIELD: &'static str = "SettingsRow.indent";

    fn write(target: &mut SettingsRow, value: u32) {
        target.indent = value.min(u32::from(u8::MAX)) as u8;
    }

    fn differs(target: &SettingsRow, value: &u32) -> bool {
        u32::from(target.indent) != (*value).min(u32::from(u8::MAX))
    }
}

impl StyledComponent for SettingsCollapsibleCard {
    fn node_style(&self) -> &NodeStyle {
        &self.style
    }

    fn node_style_mut(&mut self) -> &mut NodeStyle {
        &mut self.style
    }
}

/// Bindable fields of [`SettingsCollapsibleCard`].
#[allow(non_camel_case_types)]
#[doc(hidden)]
pub mod settings_collapsible_card {
    pub struct expanded;
    pub struct disabled;
    pub struct header_chrome;
    pub struct disclosure_placement;
    pub struct highlighted;
    pub struct accessible_name;
    pub struct size;
}

macro_rules! collapsible_card_fields {
    ($($field:ident: $ty:ty),* $(,)?) => {
        $(
            impl FieldWrite<SettingsCollapsibleCard, $ty> for settings_collapsible_card::$field {
                const FIELD: &'static str = concat!("SettingsCollapsibleCard.", stringify!($field));

                fn write(target: &mut SettingsCollapsibleCard, value: $ty) {
                    target.$field = value;
                }

                fn differs(target: &SettingsCollapsibleCard, value: &$ty) -> bool {
                    target.$field != *value
                }
            }
        )*

        pub trait SettingsCollapsibleCardElExt<K>: Sized {
            $(
                fn $field(self, value: impl IntoProp<$ty>) -> Self;
            )*
            /// Accessible name synced to the container's AccessKit state.
            fn accessible_name(self, value: impl IntoProp<Option<Arc<str>>>) -> Self;
            /// What the card shows in its header, collapsed or not.
            fn summary(self, view: impl IntoView) -> Self;
            /// What it shows while expanded.
            fn details(self, view: impl IntoView) -> Self;
            /// A control at the end of the header.
            fn accessory(self, view: impl IntoView) -> Self;
        }

        impl<K> SettingsCollapsibleCardElExt<K> for El<SettingsCollapsibleCard, K> {
            $(
                #[track_caller]
                fn $field(self, value: impl IntoProp<$ty>) -> Self {
                    self.prop::<$ty, settings_collapsible_card::$field>(value)
                }
            )*

            #[track_caller]
            fn accessible_name(self, value: impl IntoProp<Option<Arc<str>>>) -> Self {
                self.prop::<Option<Arc<str>>, settings_collapsible_card::accessible_name>(value)
            }

            fn summary(self, view: impl IntoView) -> Self {
                self.slot(view, SettingsCollapsibleCard::summary)
            }

            fn details(self, view: impl IntoView) -> Self {
                self.slot(view, SettingsCollapsibleCard::details)
            }

            fn accessory(self, view: impl IntoView) -> Self {
                self.slot(view, SettingsCollapsibleCard::accessory)
            }
        }
    };
}

collapsible_card_fields! {
    expanded: bool,
    disabled: bool,
    header_chrome: CollapsibleHeaderChrome,
    disclosure_placement: DisclosurePlacement,
    highlighted: bool,
    size: nana_ui_core::ControlSize,
}

impl FieldWrite<SettingsCollapsibleCard, Option<Arc<str>>>
    for settings_collapsible_card::accessible_name
{
    const FIELD: &'static str = "SettingsCollapsibleCard.accessible_name";

    fn write(target: &mut SettingsCollapsibleCard, value: Option<Arc<str>>) {
        target.accessible_name = value.filter(|name| !name.is_empty());
    }

    fn differs(target: &SettingsCollapsibleCard, value: &Option<Arc<str>>) -> bool {
        let normalized = value.as_ref().filter(|name| !name.is_empty());
        target.accessible_name.as_ref() != normalized
    }
}

pub trait SettingsPageElExt<K>: Sized {
    /// The page's content, under its header in its scroll area.
    fn content(self, view: impl IntoView) -> Self;
}

impl<K> SettingsPageElExt<K> for El<SettingsPage, K> {
    fn content(self, view: impl IntoView) -> Self {
        self.slot(view, SettingsPage::content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_runtime::__framework::cx_assembled_slot;
    use nana_ui_runtime::view::{signal, switch};
    use nana_ui_runtime::{AppContext, DocumentId, Entity, StableNodeId, Stack, Switch};

    fn new_context() -> AppContext {
        let mut cx = AppContext::new();
        crate::register_builtins(&mut cx);
        cx
    }

    fn children(cx: &AppContext, id: StableNodeId) -> Vec<StableNodeId> {
        cx.world()
            .node(id)
            .map(|node| node.children.clone())
            .unwrap_or_default()
    }

    /// What the world shows at `id`: a row projects its copy straight into
    /// the world.
    fn text(cx: &AppContext, id: StableNodeId) -> String {
        cx.world().text(id).unwrap_or_default().to_owned()
    }

    /// `label_colors` reaches the label alone, and follows its binding.
    #[test]
    fn label_colors_tint_only_the_label() {
        use nana_ui_core::{ColorOverrides, SemanticColor, SemanticColorRole};
        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
        let root = cx.create_component(document, Stack::column(0.0)).unwrap();
        let purple = Arc::new(
            ColorOverrides::new().with(SemanticColorRole::Text, SemanticColor::rgb8(151, 66, 165)),
        );
        let colors = signal(Some(Arc::clone(&purple)));
        cx.mount_view(root.stable_id(), move || {
            settings_row("曲线")
                .hint("说明")
                .label_colors(colors)
                .control(switch("").checked(true))
        })
        .unwrap();
        cx.flush_reactive().unwrap();

        let row = Entity::<SettingsRow>::from_stable_id(children(&cx, root.stable_id())[0]);
        let (label, hint) = cx
            .read(row, |row| (row.label_slot.unwrap(), row.hint_slot.unwrap()))
            .unwrap();
        let overrides =
            |cx: &AppContext, id| cx.world().node_style(id).unwrap().theme_colors().cloned();
        assert_eq!(overrides(&cx, label), Some((*purple).clone()));
        assert_eq!(overrides(&cx, hint), None);

        colors.set(None);
        cx.flush_reactive().unwrap();
        assert_eq!(overrides(&cx, label), None);
    }

    /// A row from a view has the shape of one built by hand: its copy (label
    /// over hint), then its control, and the row points at all three.
    #[test]
    fn a_view_row_is_assembled_like_a_leaf_row() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
        let root = cx.create_component(document, Stack::column(0.0)).unwrap();
        let label = signal(Arc::<str>::from("提高 GPU 优先级"));
        let hint = signal(Some(Arc::<str>::from("优先把渲染交给高性能 GPU")));
        cx.mount_view(root.stable_id(), move || {
            settings_row(label)
                .hint(hint)
                .divided(true)
                .control(switch("").checked(true))
        })
        .unwrap();
        cx.flush_reactive().unwrap();

        let row = children(&cx, root.stable_id())[0];
        let entity = Entity::<SettingsRow>::from_stable_id(row);
        let (control, label_slot, hint_slot) = cx
            .read(entity, |row| (row.control, row.label_slot, row.hint_slot))
            .unwrap();
        let copy = cx_assembled_slot::<crate::settings::SettingsRowAssembled>(&cx, row)
            .and_then(|s| s.copy_slot)
            .unwrap();
        let (control, label_slot, hint_slot) =
            (control.unwrap(), label_slot.unwrap(), hint_slot.unwrap());
        assert_eq!(children(&cx, row), [copy, control]);
        assert_eq!(children(&cx, copy), [label_slot, hint_slot]);
        assert!(
            cx.read(Entity::<Switch>::from_stable_id(control), |s| s.checked)
                .unwrap()
        );
        assert_eq!(text(&cx, label_slot), "提高 GPU 优先级");
        assert_eq!(text(&cx, hint_slot), "优先把渲染交给高性能 GPU");

        // The copy follows the row's bindings; the nodes stay.
        label.set(Arc::from("HDR"));
        hint.set(None);
        cx.flush_reactive().unwrap();
        assert_eq!(children(&cx, row), [copy, control]);
        assert_eq!(text(&cx, label_slot), "HDR");
        assert!(
            cx.world().node_style(hint_slot).unwrap().layout.hidden,
            "a row without a hint keeps no empty line"
        );
    }

    /// The row's label names the control it holds for assistive technology,
    /// and follows the row's label; a control with a label of its own keeps
    /// it, and a select is named by its row, not by the option it shows.
    #[test]
    fn a_row_label_names_the_control_it_holds() {
        use nana_ui_runtime::view::{IntoView, column, select};
        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
        let label = signal(Arc::<str>::from("深色模式"));
        let view = cx
            .mount_view_root(document, move || {
                column()
                    .children((
                        settings_row(label).control(switch("")),
                        settings_row("通知").control(switch("静音")),
                        settings_row("字号").control(
                            select()
                                .options(vec![nana_ui_runtime::SelectOption::new("m", "中")])
                                .value(Some(Arc::from("m"))),
                        ),
                    ))
                    .into_any()
            })
            .unwrap();
        cx.layout_document(document, nana_ui_runtime::LayoutViewport::new(800.0, 600.0))
            .unwrap();
        let rows = children(&cx, view.roots()[0]);
        let control = |cx: &AppContext, row: StableNodeId| {
            cx.read(Entity::<SettingsRow>::from_stable_id(row), |row| {
                row.control.unwrap()
            })
            .unwrap()
        };
        let name = |cx: &AppContext, id: StableNodeId| {
            cx.world()
                .project_accessibility(document)
                .into_iter()
                .find(|node| node.id == id)
                .and_then(|node| node.label.map(|label| label.to_string()))
        };
        let (dark, mute, size) = (
            control(&cx, rows[0]),
            control(&cx, rows[1]),
            control(&cx, rows[2]),
        );
        assert_eq!(name(&cx, dark).as_deref(), Some("深色模式"));
        assert_eq!(name(&cx, mute).as_deref(), Some("静音"));
        assert_eq!(name(&cx, size).as_deref(), Some("字号"));

        cx.take_system_work();
        label.set(Arc::from("HDR"));
        cx.flush_reactive().unwrap();
        let work = cx.take_system_work();
        let delta = cx.world().project_accessibility_delta(&work);
        let renamed = delta.updated.iter().find(|node| node.id == dark);
        assert_eq!(
            renamed.and_then(|node| node.label.as_deref()),
            Some("HDR"),
            "the control is projected again when the label it is named by changes"
        );
    }

    /// A control that is a box around the real ones passes the row's name
    /// on: the slider beside its readout is what a screen reader lands on.
    /// A control in the box with a name of its own keeps it, and a button
    /// is named by what it says.
    #[test]
    fn a_row_label_names_the_unnamed_controls_inside_its_control() {
        use nana_ui_runtime::view::{IntoView, button, node_ref, row, text};
        use nana_ui_widgets::view::slider;
        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
        let (volume, mute, reset, readout) = (node_ref(), node_ref(), node_ref(), node_ref());
        let view = cx
            .mount_view_root(document, move || {
                settings_row("音量")
                    .control(row().children((
                        row().children((
                            slider(0.0, 1.0, 0.1).node_ref(volume),
                            text("50%").node_ref(readout),
                        )),
                        switch("静音").node_ref(mute),
                        button("重置").node_ref(reset),
                    )))
                    .into_any()
            })
            .unwrap();
        cx.layout_document(document, nana_ui_runtime::LayoutViewport::new(800.0, 600.0))
            .unwrap();
        let entity = Entity::<SettingsRow>::from_stable_id(view.roots()[0]);
        let (label, slot) = cx
            .read(entity, |row| {
                (row.label_slot.unwrap(), row.control.unwrap())
            })
            .unwrap();
        let id = |node: nana_ui_runtime::view::NodeRef| node.get_untracked().unwrap();
        let name = |cx: &AppContext, id: StableNodeId| {
            cx.world()
                .project_accessibility(document)
                .into_iter()
                .find(|node| node.id == id)
                .and_then(|node| node.label.map(|label| label.to_string()))
        };

        assert_eq!(cx.world().labelled_by(slot), Some(label));
        assert_eq!(cx.world().labelled_by(id(volume)), Some(label));
        assert_eq!(name(&cx, id(volume)).as_deref(), Some("音量"));
        assert_eq!(cx.world().labelled_by(id(mute)), None);
        assert_eq!(name(&cx, id(mute)).as_deref(), Some("静音"));
        assert_eq!(cx.world().labelled_by(id(reset)), None);
        assert_eq!(cx.world().labelled_by(id(readout)), None);
    }

    #[test]
    fn a_view_row_matches_a_leaf_row_node_for_node() {
        let document = DocumentId::new(1).unwrap();
        let mut built = new_context();
        let root = built
            .create_component(document, Stack::column(0.0))
            .unwrap();
        let control = built
            .create_detached_component(document, Switch::new("", false))
            .unwrap();
        let row = SettingsRow::mount_leaf(
            &mut built,
            document,
            "Mipmap",
            Some("远处贴图"),
            control.stable_id(),
        )
        .unwrap();
        built.append_child(root, row).unwrap();

        let mut viewed = new_context();
        let view_root = viewed
            .create_component(document, Stack::column(0.0))
            .unwrap();
        viewed
            .mount_view(view_root.stable_id(), || {
                settings_row("Mipmap")
                    .hint("远处贴图")
                    .first_in_group(true)
                    .last_in_group(true)
                    .control(switch(""))
            })
            .unwrap();
        viewed.flush_reactive().unwrap();

        fn shape(cx: &AppContext, id: StableNodeId) -> Vec<(usize, String, String)> {
            let mut out = Vec::new();
            let mut stack = vec![(id, 0)];
            while let Some((id, depth)) = stack.pop() {
                let node = cx.world().node(id).unwrap();
                out.push((
                    depth,
                    format!("{:?}", node.kind),
                    cx.world().text(id).unwrap_or_default().to_owned(),
                ));
                for child in node.children.iter().rev() {
                    stack.push((*child, depth + 1));
                }
            }
            out
        }
        let built_row = children(&built, root.stable_id())[0];
        let viewed_row = children(&viewed, view_root.stable_id())[0];
        assert_eq!(shape(&built, built_row), shape(&viewed, viewed_row));
        let fields = |cx: &AppContext, row: StableNodeId| {
            cx.read(Entity::<SettingsRow>::from_stable_id(row), |row| {
                (
                    row.label.clone(),
                    row.hint.clone(),
                    row.stack_below,
                    row.first_in_group,
                    row.last_in_group,
                    row.divided,
                )
            })
            .unwrap()
        };
        assert_eq!(fields(&built, built_row), fields(&viewed, viewed_row));
    }

    fn row_parts(
        cx: &AppContext,
        row: StableNodeId,
    ) -> (
        StableNodeId,
        StableNodeId,
        StableNodeId,
        Option<StableNodeId>,
    ) {
        let (label, hint) = cx
            .read(Entity::<SettingsRow>::from_stable_id(row), |row| {
                (row.label_slot.unwrap(), row.hint_slot.unwrap())
            })
            .unwrap();
        let assembled = cx_assembled_slot::<crate::settings::SettingsRowAssembled>(cx, row)
            .copied()
            .unwrap();
        (
            assembled.copy_slot.unwrap(),
            label,
            hint,
            assembled.label_line_slot,
        )
    }

    /// Lay `document` out with its text shaped, as a frame does.
    fn lay_out(cx: &mut AppContext, document: DocumentId, width: f32) {
        let viewport = nana_ui_runtime::LayoutViewport::new(width, 600.0);
        cx.layout_document(document, viewport).unwrap();
        cx.shape_text_for_layout(document, &mut nana_ui_runtime::MeasureTextShaper)
            .unwrap();
        cx.layout_document(document, viewport).unwrap();
    }

    fn bounds(cx: &AppContext, id: StableNodeId) -> nana_ui_runtime::LayoutBox {
        cx.world().canonical_layout_box(id).unwrap()
    }

    /// The accessory goes on the label's line, right after the label and
    /// centred on it, in a row inline or stacked; the row is still named by
    /// its label, and the accessory is read as itself.
    #[test]
    fn a_label_accessory_sits_after_the_label_on_its_line() {
        use nana_ui_runtime::view::{IntoView, column, text as pill};
        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
        let view = cx
            .mount_view_root(document, || {
                column()
                    .children((
                        settings_row("水印去除")
                            .hint("去掉输出画面角落的标记")
                            .label_accessory(pill("尚未购买"))
                            .control(switch("")),
                        settings_row("水印去除")
                            .stacked(true)
                            .label_accessory(nana_ui_runtime::view::status_badge("尚未购买"))
                            .control(switch("")),
                    ))
                    .into_any()
            })
            .unwrap();
        lay_out(&mut cx, document, 800.0);
        for row in children(&cx, view.roots()[0]) {
            let (copy, label, hint, line) = row_parts(&cx, row);
            let line = line.expect("a row with an accessory has a label line");
            let accessory = cx
                .read(Entity::<SettingsRow>::from_stable_id(row), |row| {
                    row.label_accessory.unwrap()
                })
                .unwrap();
            assert_eq!(children(&cx, copy), [line, hint]);
            assert_eq!(children(&cx, line), [label, accessory]);
            let (label_box, accessory_box) = (bounds(&cx, label), bounds(&cx, accessory));
            assert!(accessory_box.width > 0.0);
            let gap = accessory_box.x - (label_box.x + label_box.width);
            assert!(
                (gap - nana_ui_core::space::XS).abs() < 0.5,
                "the accessory follows the label at the small gap, not the line's end: {gap}"
            );
            let centre = |b: nana_ui_runtime::LayoutBox| b.y + b.height / 2.0;
            assert!((centre(label_box) - centre(accessory_box)).abs() < 0.5);

            let named = cx
                .world()
                .project_accessibility(document)
                .into_iter()
                .find(|node| node.id == row)
                .and_then(|node| node.label.map(|label| label.to_string()));
            assert_eq!(named.as_deref(), Some("水印去除"));
        }
    }

    /// A label too long for its line gives way: it elides, and the accessory
    /// keeps the width it has beside a short one.
    #[test]
    fn a_long_label_elides_before_its_accessory_shrinks() {
        use nana_ui_runtime::view::{IntoView, column, text as pill};
        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
        let view = cx
            .mount_view_root(document, || {
                column()
                    .children((
                        settings_row("短").label_accessory(pill("尚未购买")),
                        settings_row("一个长到这一行放不下的设置项名字，后面还跟着更多的字")
                            .label_accessory(pill("尚未购买")),
                    ))
                    .into_any()
            })
            .unwrap();
        lay_out(&mut cx, document, 240.0);
        let rows = children(&cx, view.roots()[0]);
        let accessory = |cx: &AppContext, row: StableNodeId| {
            cx.read(Entity::<SettingsRow>::from_stable_id(row), |row| {
                row.label_accessory.unwrap()
            })
            .unwrap()
        };
        let natural = bounds(&cx, accessory(&cx, rows[0])).width;
        let (_, label, _, line) = row_parts(&cx, rows[1]);
        let line = bounds(&cx, line.unwrap());
        let squeezed = bounds(&cx, accessory(&cx, rows[1]));
        assert!(natural > 0.0);
        assert!((squeezed.width - natural).abs() < 0.5);
        assert!(squeezed.x + squeezed.width <= line.x + line.width + 0.5);
        assert!(bounds(&cx, label).width < line.width - natural);
    }

    /// A row without an accessory keeps its label in the copy itself; an
    /// accessory taken away hands the label back and its line goes, and one
    /// hidden by its own `when` leaves the label where it was.
    #[test]
    fn a_label_accessory_comes_and_goes() {
        use nana_ui_runtime::view::{text as pill, when};
        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
        let root = cx.create_component(document, Stack::column(0.0)).unwrap();
        let shown = signal(true);
        cx.mount_view(root.stable_id(), move || {
            settings_row("水印去除")
                .label_accessory(when(shown, || pill("尚未购买")))
                .control(switch(""))
        })
        .unwrap();
        cx.flush_reactive().unwrap();
        let row = children(&cx, root.stable_id())[0];
        let entity = Entity::<SettingsRow>::from_stable_id(row);
        let (copy, label, hint, line) = row_parts(&cx, row);
        let line = line.unwrap();
        let slot = cx.read(entity, |row| row.label_accessory.unwrap()).unwrap();
        assert_eq!(children(&cx, line), [label, slot]);
        assert_eq!(children(&cx, slot).len(), 1);

        shown.set(false);
        cx.flush_reactive().unwrap();
        assert_eq!(children(&cx, line), [label, slot]);
        assert!(children(&cx, slot).is_empty(), "the pill is gone");

        cx.update_component(entity, |row, _| row.label_accessory = None)
            .unwrap();
        assert!(SettingsRow::assemble(&mut cx, entity).unwrap());
        assert_eq!(children(&cx, copy), [label, hint]);
        assert!(
            !cx.world().contains(line),
            "the line went with the accessory"
        );
        assert_eq!(
            cx_assembled_slot::<crate::settings::SettingsRowAssembled>(&cx, entity.stable_id())
                .and_then(|s| s.label_line_slot),
            None
        );
        let style = cx.world().node_style(label).unwrap();
        assert_eq!(style.layout.width, Some(nana_ui_core::LengthSpec::Fill));
        assert_eq!(style.layout.flex_grow, Some(1.0));
        assert!(
            !SettingsRow::assemble(&mut cx, entity).unwrap(),
            "and it stays put"
        );
    }

    /// A row with no accessory is built as it was: no line, the label in the
    /// copy and filling it.
    #[test]
    fn a_row_without_an_accessory_has_no_label_line() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
        let root = cx.create_component(document, Stack::column(0.0)).unwrap();
        cx.mount_view(root.stable_id(), || settings_row("HDR").control(switch("")))
            .unwrap();
        cx.flush_reactive().unwrap();
        let row = children(&cx, root.stable_id())[0];
        let (copy, label, hint, line) = row_parts(&cx, row);
        assert_eq!(line, None);
        assert_eq!(children(&cx, copy), [label, hint]);
        let style = cx.world().node_style(label).unwrap();
        assert_eq!(style.layout.width, Some(nana_ui_core::LengthSpec::Fill));
    }

    mod help_and_notice {
        use super::*;
        use crate::view::{SettingsGroupElExt as _, controls::settings_group};
        use crate::{HintPlacement, SettingsCard, SettingsGroup};
        use nana_ui_core::ValidationIntent;
        use nana_ui_runtime::IconButton;
        use nana_ui_runtime::view::{IntoView, column, group_row_on_line, text as pill};

        fn row(cx: &AppContext, id: StableNodeId) -> Entity<SettingsRow> {
            let entity = Entity::<SettingsRow>::from_stable_id(id);
            cx.read(entity, |_| ()).expect("a settings row");
            entity
        }

        fn placement(cx: &AppContext, id: StableNodeId) -> HintPlacement {
            cx.read(row(cx, id), |row| row.effective_hint_placement())
                .unwrap()
        }

        fn help_of(cx: &AppContext, id: StableNodeId) -> Option<StableNodeId> {
            cx_assembled_slot::<crate::settings::SettingsRowAssembled>(cx, id)
                .and_then(|s| s.help_slot)
        }

        /// Every settings row under `id`, in order.
        fn rows_under(cx: &AppContext, id: StableNodeId, out: &mut Vec<StableNodeId>) {
            for child in children(cx, id) {
                if cx
                    .read(Entity::<SettingsRow>::from_stable_id(child), |_| ())
                    .is_ok()
                {
                    out.push(child);
                } else {
                    rows_under(cx, child, out);
                }
            }
        }

        /// A group or card says where the hints of the rows inside go, down
        /// through any container and nested group; a row's own choice wins,
        /// and a row in no such container keeps its hint under its name. A
        /// container that changes its mind takes its rows along.
        #[test]
        fn a_container_hands_its_hint_placement_to_the_rows_inside() {
            let document = DocumentId::new(1).unwrap();
            let mut cx = new_context();
            let view = cx
                .mount_view_root(document, || {
                    column()
                        .children((
                            widget(SettingsGroup::new().hint_placement(HintPlacement::Help))
                                .children((
                                    settings_row("a").hint("x"),
                                    settings_row("b")
                                        .hint("y")
                                        .hint_placement(HintPlacement::Below),
                                )),
                            settings_group()
                                .hint_placement(HintPlacement::Help)
                                .children(group_row_on_line(settings_row("c").hint("z")).view),
                            widget(SettingsCard::new("").hint_placement(HintPlacement::Help))
                                .children(
                                    widget(SettingsGroup::new())
                                        .children(settings_row("d").hint("w")),
                                ),
                            settings_row("e").hint("v"),
                        ))
                        .into_any()
                })
                .unwrap();
            let mut rows = Vec::new();
            rows_under(&cx, view.roots()[0], &mut rows);
            let [a, b, c, d, e] = rows[..] else {
                panic!("five rows, got {rows:?}");
            };
            let placements: Vec<_> = rows.iter().map(|&id| placement(&cx, id)).collect();
            use HintPlacement::{Below, Help};
            assert_eq!(placements, [Help, Below, Help, Help, Below]);
            for (id, has) in [(a, true), (b, false), (c, true), (d, true), (e, false)] {
                assert_eq!(help_of(&cx, id).is_some(), has, "{id:?}");
            }

            // the group takes its placement back: its rows go with it
            let group = Entity::<SettingsGroup>::from_stable_id(cx.world().parent_id(a).unwrap());
            cx.update_component(group, |group, _| group.hint_placement = None)
                .unwrap();
            assert_eq!(placement(&cx, a), Below);
            assert_eq!(help_of(&cx, a), None, "the button goes");
            let (_, _, hint, _) = row_parts(&cx, a);
            assert!(!cx.world().node_style(hint).unwrap().layout.hidden);
            cx.update_component(group, |group, _| {
                group.hint_placement = Some(Help);
            })
            .unwrap();
            assert_eq!(placement(&cx, a), Help);
            assert!(help_of(&cx, a).is_some(), "and comes back");
        }

        /// Behind a help button a row with a hint carries the button after
        /// its name, before an accessory, and stays one line tall; a row
        /// without a hint has no button. The hint is not under the name.
        #[test]
        fn a_help_row_has_a_button_only_with_a_hint_and_stays_one_line() {
            let document = DocumentId::new(1).unwrap();
            let mut cx = new_context();
            let view = cx
                .mount_view_root(document, || {
                    widget(SettingsGroup::new().hint_placement(HintPlacement::Help))
                        .children((
                            settings_row("水印去除")
                                .hint("去掉输出画面角落的标记")
                                .label_accessory(pill("尚未购买"))
                                .control(switch("")),
                            settings_row("水印去除").control(switch("")),
                        ))
                        .into_any()
                })
                .unwrap();
            lay_out(&mut cx, document, 480.0);
            let rows = children(&cx, view.roots()[0]);
            let (with, without) = (rows[0], rows[1]);

            let help = help_of(&cx, with).expect("a help button");
            let (copy, label, hint, line) = row_parts(&cx, with);
            let line = line.expect("the name's line holds the button");
            let accessory = cx
                .read(row(&cx, with), |row| row.label_accessory.unwrap())
                .unwrap();
            assert_eq!(children(&cx, line), [label, help, accessory]);
            assert_eq!(children(&cx, copy), [line, hint]);
            assert!(cx.world().node_style(hint).unwrap().layout.hidden);
            assert!(
                cx.read(Entity::<IconButton>::from_stable_id(help), |button| {
                    button.label.clone()
                })
                .unwrap()
                .as_ref()
                    == "去掉输出画面角落的标记",
                "named by the hint"
            );

            assert_eq!(help_of(&cx, without), None);
            assert_eq!(row_parts(&cx, without).3, None, "no line either");

            let (with_box, without_box) = (bounds(&cx, with), bounds(&cx, without));
            assert!(
                (with_box.height - without_box.height).abs() < 0.5,
                "the button does not raise the row: {} vs {}",
                with_box.height,
                without_box.height
            );
            let (label_box, help_box) = (bounds(&cx, label), bounds(&cx, help));
            let centre = |b: nana_ui_runtime::LayoutBox| b.y + b.height / 2.0;
            assert!((centre(label_box) - centre(help_box)).abs() < 0.5);
            // the glyph follows the name at the line's gap; its target
            // hangs out around it
            let glyph_left = help_box.x + (help_box.width - nana_ui_core::type_scale::BODY) / 2.0;
            let gap = glyph_left - (label_box.x + label_box.width);
            assert!((gap - nana_ui_core::space::XS).abs() < 0.5, "{gap}");
            assert_eq!((help_box.width, help_box.height), (24.0, 24.0));
        }

        /// A category mark (`label_mark`) stands right after the name, before
        /// the `(?)` help button and any `label_accessory`, without changing
        /// the row's single-line height or its control's accessible name.
        #[test]
        fn a_label_mark_stands_right_after_the_name_before_help_and_accessory() {
            let document = DocumentId::new(1).unwrap();
            let mut cx = new_context();
            let view = cx
                .mount_view_root(document, || {
                    widget(SettingsGroup::new().hint_placement(HintPlacement::Help))
                        .children((
                            settings_row("参数平滑")
                                .label_mark(pill("建模师"))
                                .hint("按时间常数平滑输入")
                                .label_accessory(pill("恢复默认"))
                                .control(switch("")),
                            settings_row("参数平滑").control(switch("")),
                        ))
                        .into_any()
                })
                .unwrap();
            lay_out(&mut cx, document, 480.0);
            let rows = children(&cx, view.roots()[0]);
            let (marked, plain) = (rows[0], rows[1]);

            let help = help_of(&cx, marked).expect("a help button");
            let (_, label, _, line) = row_parts(&cx, marked);
            let line = line.expect("the name's line holds mark, help, and accessory");
            let (mark, accessory, control) = cx
                .read(row(&cx, marked), |row| {
                    (
                        row.label_mark.unwrap(),
                        row.label_accessory.unwrap(),
                        row.control.unwrap(),
                    )
                })
                .unwrap();
            assert_eq!(children(&cx, line), [label, mark, help, accessory]);
            assert!(
                bounds(&cx, mark).x < bounds(&cx, help).x
                    && bounds(&cx, help).x < bounds(&cx, accessory).x
            );
            assert!(
                (bounds(&cx, marked).height - bounds(&cx, plain).height).abs() < 0.5,
                "label_mark keeps the single-line height"
            );
            assert_eq!(
                cx.world()
                    .project_accessibility(document)
                    .into_iter()
                    .find(|node| node.id == control)
                    .and_then(|node| node.label)
                    .as_deref(),
                Some("参数平滑")
            );
        }

        /// The hint opened from the button shows in the button's tooltip,
        /// not in the row: the row keeps its height and only the notice
        /// stands under its main line, above the row's divider and across
        /// the row; the control stays centred on the name.
        #[test]
        fn the_opened_hint_leaves_the_row_and_the_notice_stands_under_it() {
            let document = DocumentId::new(1).unwrap();
            let mut cx = new_context();
            let view = cx
                .mount_view_root(document, || {
                    column()
                        .children(
                            settings_row("端口")
                                .hint("编辑器在这个端口上监听")
                                .hint_placement(HintPlacement::Help)
                                .notice("改了以后要重启编辑器")
                                .divided(true)
                                .control(switch("")),
                        )
                        .into_any()
                })
                .unwrap();
            let id = children(&cx, view.roots()[0])[0];
            let entity = row(&cx, id);
            let help = help_of(&cx, id).unwrap();
            lay_out(&mut cx, document, 480.0);
            let closed_height = bounds(&cx, id).height;
            assert!(
                cx.activate_icon_button(Entity::<IconButton>::from_stable_id(help))
                    .unwrap()
            );
            lay_out(&mut cx, document, 480.0);
            let assembled = cx_assembled_slot::<crate::settings::SettingsRowAssembled>(&cx, id)
                .copied()
                .unwrap();
            let (control, label) = cx
                .read(entity, |row| {
                    (row.control.unwrap(), row.label_slot.unwrap())
                })
                .unwrap();
            let (main, notice) = (assembled.main_slot.unwrap(), assembled.notice_slot.unwrap());
            assert!(cx.read(entity, |row| row.help_open).unwrap());
            assert!(
                nana_ui_runtime::__framework::cx_tooltip_pinned(&cx, help),
                "the tooltip holds the hint"
            );
            assert_eq!(children(&cx, id), [main, notice]);

            let (row_box, main_box) = (bounds(&cx, id), bounds(&cx, main));
            let notice_box = bounds(&cx, notice);
            assert!(
                (row_box.height - closed_height).abs() < 0.5,
                "opening the hint does not raise the row"
            );
            assert!(notice_box.y >= main_box.y + main_box.height - 0.5);
            let divider = cx
                .world()
                .node_style(id)
                .unwrap()
                .layout
                .border_sides
                .bottom_width
                .expect("a divided row rules its bottom edge");
            assert!(
                notice_box.y + notice_box.height <= row_box.y + row_box.height - divider + 0.5,
                "above the divider"
            );
            assert!((notice_box.x - row_box.x).abs() < 0.5);
            assert!(
                (notice_box.width - row_box.width).abs() < 0.5,
                "across the row"
            );
            let centre = |b: nana_ui_runtime::LayoutBox| b.y + b.height / 2.0;
            let offset = centre(bounds(&cx, control)) - centre(bounds(&cx, label));
            assert!(
                offset.abs() <= 1.0,
                "the control stays on the name: {offset}"
            );

            assert!(
                cx.activate_icon_button(Entity::<IconButton>::from_stable_id(help))
                    .unwrap()
            );
            assert!(!cx.read(entity, |row| row.help_open).unwrap());
            assert!(!nana_ui_runtime::__framework::cx_tooltip_pinned(&cx, help));
        }

        /// A row without a notice keeps no room for one, before it has had
        /// one and after; an error takes the notice line over, in Danger,
        /// and gives it back when it clears.
        #[test]
        fn a_notice_takes_room_only_while_there_is_one() {
            let document = DocumentId::new(1).unwrap();
            let mut cx = new_context();
            let notice = signal(None::<Arc<str>>);
            let error = signal(None::<Arc<str>>);
            let view = cx
                .mount_view_root(document, move || {
                    column()
                        .children((
                            settings_row("缓存文件夹")
                                .notice(notice)
                                .error(error)
                                .divided(true)
                                .control(switch("")),
                            settings_row("缓存文件夹").divided(true).control(switch("")),
                        ))
                        .into_any()
                })
                .unwrap();
            lay_out(&mut cx, document, 480.0);
            let rows = children(&cx, view.roots()[0]);
            let (id, plain) = (rows[0], rows[1]);
            let height = |cx: &AppContext, id: StableNodeId| bounds(cx, id).height;
            let slots = |cx: &AppContext| {
                cx_assembled_slot::<crate::settings::SettingsRowAssembled>(cx, id)
                    .map(|s| (s.notice_slot, s.notice_glyph_slot, s.notice_text_slot))
                    .unwrap_or((None, None, None))
            };
            assert_eq!(slots(&cx).0, None);
            assert!((height(&cx, id) - height(&cx, plain)).abs() < 0.5);

            notice.set(Some("重启后生效".into()));
            cx.flush_reactive().unwrap();
            lay_out(&mut cx, document, 480.0);
            let (slot, glyph, text) = slots(&cx);
            let (slot, glyph, text) = (slot.unwrap(), glyph.unwrap(), text.unwrap());
            assert!(height(&cx, id) > height(&cx, plain) + 8.0);
            assert_eq!(cx.world().text(text), Some("重启后生效"));
            let tone = |cx: &AppContext| cx.world().node_style(text).unwrap().foreground_role();
            assert_eq!(
                tone(&cx),
                Some(nana_ui_core::SemanticColorRole::Text),
                "a caution reads in the text colour"
            );
            let icon = |cx: &AppContext| match nana_ui_runtime::__framework::world_widget_visual_as::<
                nana_ui_runtime::IconVisual,
            >(cx.world(), glyph)
            {
                Some(visual) => visual.icon,
                None => panic!("expected an icon visual on glyph node"),
            };
            assert_eq!(icon(&cx), nana_ui_runtime::Icons::AlertTriangle);
            let spoken = cx.world().accessibility(id).unwrap();
            assert!(!spoken.invalid, "a caution is no error");
            assert_eq!(spoken.description.as_deref(), Some("重启后生效"));

            error.set(Some("文件夹不可写".into()));
            cx.flush_reactive().unwrap();
            assert_eq!(
                cx.world().text(text),
                Some("文件夹不可写"),
                "the error first"
            );
            assert_eq!(tone(&cx), Some(nana_ui_core::SemanticColorRole::Danger));
            assert_eq!(icon(&cx), nana_ui_runtime::Icons::CircleX);
            assert!(cx.world().accessibility(id).unwrap().invalid);

            cx.update_component(row(&cx, id), |row, _| {
                row.notice_tone = ValidationIntent::Danger;
            })
            .unwrap();
            error.set(None);
            cx.flush_reactive().unwrap();
            assert_eq!(cx.world().text(text), Some("重启后生效"));
            assert!(
                cx.world().accessibility(id).unwrap().invalid,
                "a Danger notice reads as one"
            );

            notice.set(None);
            cx.flush_reactive().unwrap();
            lay_out(&mut cx, document, 480.0);
            assert_eq!(slots(&cx).0, Some(slot), "kept");
            assert!(cx.world().node_style(slot).unwrap().layout.hidden);
            assert!(
                (height(&cx, id) - height(&cx, plain)).abs() < 0.5,
                "no room, no gap: {} vs {}",
                height(&cx, id),
                height(&cx, plain)
            );
        }
    }

    mod flash {
        use super::*;
        use nana_ui_runtime::{AnimatableProperty, MotionValue, MutationQueue};
        use std::time::Duration;

        const FRAME: Duration = Duration::from_millis(16);

        fn flash_of(cx: &AppContext, row: StableNodeId) -> Option<StableNodeId> {
            cx_assembled_slot::<crate::settings::SettingsRowAssembled>(cx, row)
                .and_then(|s| s.flash_slot)
        }

        fn opacity(cx: &AppContext, id: StableNodeId, at: Duration) -> Option<f32> {
            match cx
                .world()
                .presentation_applied_value(id, AnimatableProperty::Opacity, at)
            {
                Some(MotionValue::Scalar(value)) => Some(value),
                _ => None,
            }
        }

        fn mounted() -> (AppContext, DocumentId, StableNodeId, StableNodeId) {
            let document = DocumentId::new(1).unwrap();
            let mut cx = new_context();
            let root = cx.create_component(document, Stack::column(0.0)).unwrap();
            cx.mount_view(root.stable_id(), || {
                (
                    settings_row("HDR").divided(true).control(switch("")),
                    settings_row("Mipmap").control(switch("")),
                )
            })
            .unwrap();
            cx.flush_reactive().unwrap();
            lay_out(&mut cx, document, 480.0);
            let row = children(&cx, root.stable_id())[0];
            (cx, document, root.stable_id(), row)
        }

        fn length(cx: &AppContext) -> Duration {
            cx.world()
                .theme()
                .duration(nana_ui_core::MotionRole::Attention)
        }

        /// The tint shows at once, holds, fades on the presentation layer
        /// from the next frame, and is gone at the end; the row's own
        /// background and layout never change, and pointers go through it.
        #[test]
        fn a_flash_tints_the_row_then_leaves_nothing() {
            let (mut cx, document, _, row) = mounted();
            let entity = Entity::<SettingsRow>::from_stable_id(row);
            let before = children(&cx, row);
            let boxes =
                |cx: &AppContext| before.iter().map(|id| bounds(cx, *id)).collect::<Vec<_>>();
            let laid_out = boxes(&cx);
            let row_box = bounds(&cx, row);
            let control = cx.read(entity, |row| row.control.unwrap()).unwrap();
            let control_box = bounds(&cx, control);
            let hit = cx.world().hit_test(
                document,
                control_box.x + control_box.width / 2.0,
                control_box.y + control_box.height / 2.0,
            );

            SettingsRow::flash(&mut cx, entity).unwrap();
            let flash = flash_of(&cx, row).expect("the row paints a tint");
            assert_eq!(children(&cx, row)[0], flash, "under everything else");
            let style = cx.world().node_style(flash).unwrap();
            assert_eq!(
                style.background_role(),
                Some(nana_ui_core::SemanticColorRole::Selected)
            );
            assert_eq!(cx.world().node_style(row).unwrap().background_role(), None);
            assert_eq!(opacity(&cx, flash, Duration::ZERO), None, "shown in full");

            lay_out(&mut cx, document, 480.0);
            assert_eq!(boxes(&cx), laid_out, "out of flow");
            assert_eq!(bounds(&cx, row), row_box);
            let tint = bounds(&cx, flash);
            let inset = nana_ui_core::ControlPadding::ListItem.resolve(cx.world().theme_metrics());
            assert!((tint.x - (row_box.x - inset)).abs() < 0.5);
            assert!((tint.width - (row_box.width + inset * 2.0)).abs() < 0.5);
            assert!((tint.y - row_box.y).abs() < 0.5);
            // The divider is the row's border, under its padding box.
            assert!(tint.height <= row_box.height && tint.height > row_box.height - 2.0);
            assert_eq!(
                cx.world().hit_test(
                    document,
                    control_box.x + control_box.width / 2.0,
                    control_box.y + control_box.height / 2.0,
                ),
                hit
            );
            assert_ne!(
                cx.world().hit_test(document, tint.x + 1.0, tint.y + 1.0),
                Some(flash)
            );

            // The next frame starts it.
            let start = FRAME;
            cx.advance_animations(start);
            let length = length(&cx);
            assert_eq!(opacity(&cx, flash, start + length / 10), Some(1.0), "held");
            let fading = opacity(&cx, flash, start + length / 2).unwrap();
            assert!(fading > 0.0 && fading < 1.0, "{fading}");
            assert!(opacity(&cx, flash, start + length * 9 / 10).unwrap() < fading);

            cx.advance_animations(start + length / 2);
            assert!(cx.world().contains(flash));
            cx.advance_animations(start + length);
            assert!(!cx.world().contains(flash), "nothing is left of it");
            assert_eq!(flash_of(&cx, row), None);
            assert_eq!(children(&cx, row), before);
            assert_eq!(cx.world().node_style(row).unwrap().background_role(), None);
            let id = nana_ui_runtime::component_animation_id(
                nana_ui_runtime::component_animation_kinds::ATTENTION,
                flash,
            )
            .unwrap();
            assert!(!cx.world().animation_is_live(id));

            // A view commit after it reassembles the row as it was.
            assert!(!SettingsRow::assemble(&mut cx, entity).unwrap());
        }

        /// The hold is the installed theme's share of the flash.
        #[test]
        fn the_hold_is_the_installed_themes() {
            let (mut cx, _, _, row) = mounted();
            let mut held = nana_ui_core::ThemeDefinition::NANA_DARK;
            held.motion.attention_hold = 0.6;
            let mut install = MutationQueue::new();
            install.set_theme_tokens(Arc::new(held.bump().compile().expect("compiles")));
            cx.commit_mutations(install).unwrap();
            SettingsRow::flash(&mut cx, Entity::from_stable_id(row)).unwrap();
            let flash = flash_of(&cx, row).unwrap();
            let start = FRAME;
            cx.advance_animations(start);
            let length = length(&cx);
            assert_eq!(opacity(&cx, flash, start + length / 2), Some(1.0), "held");
            assert!(opacity(&cx, flash, start + length * 8 / 10).unwrap() < 1.0);
        }

        /// Reduced motion keeps the tint still for the same time, then takes
        /// it away at once.
        #[test]
        fn reduced_motion_holds_the_tint_without_fading() {
            let (mut cx, _, _, row) = mounted();
            cx.set_reduced_motion(true);
            SettingsRow::flash(&mut cx, Entity::from_stable_id(row)).unwrap();
            let flash = flash_of(&cx, row).unwrap();
            let start = FRAME;
            cx.advance_animations(start);
            let length = length(&cx);
            for share in [1, 5, 9] {
                assert_eq!(opacity(&cx, flash, start + length * share / 10), Some(1.0));
            }
            cx.advance_animations(start + length / 2);
            assert!(cx.world().contains(flash));
            cx.advance_animations(start + length);
            assert!(!cx.world().contains(flash));
        }

        /// Flashing again while it fades shows it in full and runs it over
        /// from the next frame, on the same tint.
        #[test]
        fn flashing_again_starts_over() {
            let (mut cx, _, _, row) = mounted();
            let entity = Entity::<SettingsRow>::from_stable_id(row);
            SettingsRow::flash(&mut cx, entity).unwrap();
            let flash = flash_of(&cx, row).unwrap();
            let first = FRAME;
            cx.advance_animations(first);
            let length = length(&cx);
            let later = first + length * 7 / 10;
            cx.advance_animations(later);
            assert!(opacity(&cx, flash, later).unwrap() < 1.0);

            SettingsRow::flash(&mut cx, entity).unwrap();
            assert_eq!(flash_of(&cx, row), Some(flash), "the same tint");
            assert_eq!(opacity(&cx, flash, later), None, "full again");
            let again = later + FRAME;
            cx.advance_animations(again);
            assert_eq!(opacity(&cx, flash, again + length / 10), Some(1.0));
            cx.advance_animations(first + length);
            assert!(cx.world().contains(flash), "the first run's end is past");
            cx.advance_animations(again + length);
            assert!(!cx.world().contains(flash));
        }

        /// A row taken away mid-flash takes its tint and timeline with it.
        #[test]
        fn a_row_removed_mid_flash_takes_the_flash_with_it() {
            let (mut cx, _, _, row) = mounted();
            let entity = Entity::<SettingsRow>::from_stable_id(row);
            SettingsRow::flash(&mut cx, entity).unwrap();
            let flash = flash_of(&cx, row).unwrap();
            cx.advance_animations(FRAME);
            let id = nana_ui_runtime::component_animation_id(
                nana_ui_runtime::component_animation_kinds::ATTENTION,
                flash,
            )
            .unwrap();
            assert!(cx.world().animation_is_live(id));
            cx.remove_view(entity).unwrap();
            assert!(!cx.world().contains(flash));
            assert!(!cx.world().animation_is_live(id));
            cx.advance_animations(FRAME + length(&cx));
        }
    }

    /// Rows with one label column line their controls up at its edge, are
    /// only as tall as their controls, keep a trailing node after the
    /// control, and still put the control under the label once narrow.
    #[test]
    fn label_column_rows_line_their_controls_up() {
        use nana_ui_runtime::view::{IntoView, column, row, text_input};
        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
        let width = signal(360.0_f32);
        let view = cx
            .mount_view_root(document, move || {
                column()
                    .bind(move |c: &mut Stack| {
                        c.layout_mut().width = Some(nana_ui_core::LengthSpec::Px(width.get()))
                    })
                    .children((
                        settings_row("名称")
                            .label_column(Some(96.0))
                            .control(text_input().bind(|c| {
                                c.style.layout_mut().width = Some(nana_ui_core::LengthSpec::Fill)
                            })),
                        settings_row("一个很长很长的标签")
                            .label_column(Some(96.0))
                            .control(switch(""))
                            .trailing(switch("重置")),
                        // a trailing row of buttons that asks for the full width
                        settings_row("路径")
                            .label_column(Some(96.0))
                            .control(text_input().key("path").bind(|c| {
                                let l = c.style.layout_mut();
                                l.flex_basis = Some(nana_ui_core::LengthSpec::Px(0.0));
                                l.flex_grow = Some(1.0);
                                l.min_width = Some(nana_ui_core::LengthSpec::Px(0.0));
                            }))
                            .trailing(
                                row()
                                    .bind(|c: &mut Stack| {
                                        c.layout_mut().width = Some(nana_ui_core::LengthSpec::Fill)
                                    })
                                    .children((switch("浏览"),)),
                            ),
                    ))
                    .into_any()
            })
            .unwrap();
        let viewport = nana_ui_runtime::LayoutViewport::new(800.0, 600.0);
        let settle = |cx: &mut AppContext| {
            cx.flush_reactive().unwrap();
            cx.layout_document(document, viewport).unwrap();
            cx.layout_document(document, viewport).unwrap();
        };
        settle(&mut cx);
        let rows = children(&cx, view.roots()[0]);
        let parts = |cx: &AppContext, row: StableNodeId| {
            let (control, trailing) = cx
                .read(Entity::<SettingsRow>::from_stable_id(row), |row| {
                    (row.control.unwrap(), row.trailing)
                })
                .unwrap();
            let copy = cx_assembled_slot::<crate::settings::SettingsRowAssembled>(cx, row)
                .and_then(|s| s.copy_slot)
                .unwrap();
            (control, copy, trailing)
        };
        let layout =
            |cx: &AppContext, id: StableNodeId| cx.world().canonical_layout_box(id).unwrap();
        let (name, name_copy, _) = parts(&cx, rows[0]);
        let (toggle, toggle_copy, reset) = parts(&cx, rows[1]);
        let reset = reset.unwrap();
        for (row, copy, control) in [(rows[0], name_copy, name), (rows[1], toggle_copy, toggle)] {
            let (row, copy, control) = (layout(&cx, row), layout(&cx, copy), layout(&cx, control));
            assert_eq!(
                copy.width, 96.0,
                "the label keeps its column, long or short"
            );
            assert_eq!(
                control.x,
                row.x + 96.0 + ROW_GAP,
                "controls start at the column's edge"
            );
            assert_eq!(
                row.height,
                control.height.max(copy.height),
                "no band around the row"
            );
        }
        assert_eq!(
            layout(&cx, name).x + layout(&cx, name).width,
            layout(&cx, rows[0]).x + 360.0,
            "a control that fills reaches the row's end"
        );
        assert!(layout(&cx, reset).x >= layout(&cx, toggle).x + layout(&cx, toggle).width);
        let (path, _, browse) = parts(&cx, rows[2]);
        let (path_box, browse_box) = (layout(&cx, path), layout(&cx, browse.unwrap()));
        assert!(
            path_box.width >= 96.0 - 0.5,
            "the control keeps its minimum beside a full-width trailing node: {path_box:?} {browse_box:?}"
        );
        assert!(browse_box.x + browse_box.width <= layout(&cx, rows[2]).x + 360.0 + 0.5);
        let path_of = cx.assembly_path(path).unwrap_or_default();
        assert!(
            path_of.rsplit('/').next() == Some("path"),
            "a slot's control keeps the key it was declared with: {path_of}"
        );

        // the minimum is the installed theme's: three control heights
        let value = cx.world().parent_id(path).unwrap();
        assert_eq!(layout(&cx, value).width, 96.0, "held at its minimum");
        let compact = nana_ui_core::COMPACT_METRICS;
        cx.set_style_tokens(
            nana_ui_core::ThemeAppearance::Dark,
            compact,
            nana_ui_core::SemanticPalette::dark(),
            nana_ui_core::SemanticPalette::dark().surface,
        )
        .unwrap();
        settle(&mut cx);
        assert_eq!(layout(&cx, value).width, compact.control_height * 3.0);
        cx.set_style_tokens(
            nana_ui_core::ThemeAppearance::Dark,
            nana_ui_core::UI_METRICS,
            nana_ui_core::SemanticPalette::dark(),
            nana_ui_core::SemanticPalette::dark().surface,
        )
        .unwrap();

        // narrower than a label column and a control, the control goes under
        width.set(180.0);
        settle(&mut cx);
        let (copy, control) = (layout(&cx, name_copy), layout(&cx, name));
        assert!(control.y >= copy.y + copy.height);
    }

    #[test]
    fn settings_row_indent_and_content_aware_auto_stack() {
        use nana_ui_runtime::view::{IntoView, column};
        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
        let view = cx
            .mount_view_root(document, || {
                column()
                    .children((
                        settings_row("Nested setting").indent(2).control(switch("")),
                        widget(
                            SettingsRow::new("A fairly long label that needs space")
                                .auto_stack(true),
                        )
                        .control(switch("")),
                    ))
                    .into_any()
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        lay_out(&mut cx, document, 480.0);

        let rows = children(&cx, view.roots()[0]);
        let indent_style = cx.world().node_style(rows[0]).unwrap();
        let expected_indent =
            nana_ui_core::SpacingTokens::DEFAULT.resolve(nana_ui_core::SpacingStep::Xl) * 2.0;
        assert_eq!(
            indent_style.layout.padding_left,
            Some(nana_ui_core::LengthSpec::Px(expected_indent))
        );
        assert!(indent_style.layout.theme.padding_left.is_some());

        // Narrow viewport triggers content-aware auto-stacking without explicit stack_below.
        lay_out(&mut cx, document, 140.0);
        SettingsRow::refresh_layout(&mut cx, rows[1]).unwrap();
        lay_out(&mut cx, document, 140.0);
        let auto_style = cx.world().node_style(rows[1]).unwrap();
        assert_eq!(
            auto_style.layout.direction,
            Some(nana_ui_runtime::FlexDirection::Column)
        );
    }

    /// What stands after a row's name counts for the room it takes on the
    /// line and no more: the help glyph without its reach over the gaps, an
    /// accessory that grows to the line's end not as wide as it grew. A pass
    /// before the row has a width does not send its control under the name.
    #[test]
    fn auto_stack_counts_what_the_line_needs() {
        use nana_ui_runtime::view::IntoView;
        let row_at = |width: f32, help: bool, grows: bool| {
            let document = DocumentId::new(1).unwrap();
            let mut cx = new_context();
            let view = cx
                .mount_view_root(document, move || {
                    let row = settings_row("A name long enough to matter")
                        .hint_placement(HintPlacement::Help)
                        .auto_stack(true)
                        .control(widget(nana_ui_runtime::Stack::row(0.0).with_layout(
                            |layout| {
                                layout.width = Some(nana_ui_core::LengthSpec::Px(80.0));
                                layout.height = Some(nana_ui_core::LengthSpec::Px(24.0));
                            },
                        )));
                    let row = if help {
                        row.hint("How deep it goes")
                    } else {
                        row
                    };
                    if grows {
                        let anchor =
                            nana_ui_runtime::Stack::row(0.0)
                                .grow(1.0)
                                .with_layout(|layout| {
                                    layout.height = Some(nana_ui_core::LengthSpec::Px(4.0));
                                });
                        row.label_accessory(widget(anchor)).into_any()
                    } else {
                        row.into_any()
                    }
                })
                .unwrap();
            cx.flush_reactive().unwrap();
            let row = view.roots()[0];
            for width in [0.0, width, width, width] {
                lay_out(&mut cx, document, width);
                SettingsRow::refresh_layout(&mut cx, row).unwrap();
            }
            (cx, row)
        };
        // The narrowest row that is still one line.
        let least = |help: bool, grows: bool| {
            (280..800)
                .map(|width| width as f32)
                .find(|width| {
                    let (cx, row) = row_at(*width, help, grows);
                    cx.world().node_style(row).unwrap().layout.direction
                        == Some(nana_ui_runtime::FlexDirection::Row)
                })
                .unwrap()
        };
        let plain = least(false, false);
        let grows = least(false, true);
        assert!((grows - plain - ROW_GAP).abs() <= 1.0, "{plain} {grows}");

        let (cx, row) = row_at(799.0, true, false);
        let (_, label, _, _) = row_parts(&cx, row);
        let help = cx_assembled_slot::<crate::settings::SettingsRowAssembled>(&cx, row)
            .and_then(|assembled| assembled.help_slot)
            .unwrap();
        let (label, help) = (bounds(&cx, label), bounds(&cx, help));
        let reach = ROW_GAP - (help.x - label.x - label.width);
        assert!(reach > 0.0, "the glyph's button reaches over its gap");
        let takes = ROW_GAP + help.width - 2.0 * reach;
        assert!((least(true, false) - plain - takes).abs() <= 1.0);
    }

    /// Where a row's control stands follows from the row's width alone, not
    /// from the widths it had before: widening from nothing, it is on the
    /// line from the same width as one that narrows.
    #[test]
    fn auto_stack_goes_by_the_width_alone() {
        use nana_ui_runtime::view::IntoView;
        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
        let view = cx
            .mount_view_root(document, || {
                settings_row("A name long enough to matter")
                    .hint_placement(HintPlacement::Help)
                    .hint("How deep it goes")
                    .auto_stack(true)
                    .control(widget(nana_ui_runtime::Stack::row(0.0).with_layout(
                        |layout| {
                            layout.width = Some(nana_ui_core::LengthSpec::Px(184.0));
                            layout.height = Some(nana_ui_core::LengthSpec::Px(24.0));
                        },
                    )))
                    .into_any()
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        let row = view.roots()[0];
        let mut one_line = |width: f32| {
            for _ in 0..3 {
                lay_out(&mut cx, document, width);
                SettingsRow::refresh_layout(&mut cx, row).unwrap();
            }
            cx.world().node_style(row).unwrap().layout.direction
                == Some(nana_ui_runtime::FlexDirection::Row)
        };
        // As every row stands before its page has a width.
        assert!(!one_line(0.0));
        let widening: Vec<_> = (281..600).map(|width| one_line(width as f32)).collect();
        let mut narrowing: Vec<_> = (281..600)
            .rev()
            .map(|width| one_line(width as f32))
            .collect();
        narrowing.reverse();
        assert_eq!(widening, narrowing);
        assert!(!widening[0] && widening[widening.len() - 1]);
    }

    /// In a scroll area that makes room for its bar only while it shows, a
    /// row whose hint wraps beside the control is taller on one line than on
    /// two. It takes the arrangement it has beside the bar whether or not
    /// the bar shows, so the bar and the row do not chase each other, and
    /// the width it comes from makes no difference to the arrangement.
    #[test]
    fn auto_stack_settles_beside_a_bar_that_comes_and_goes() {
        use nana_ui_core::LengthSpec::{Fill, Percent, Px};
        use nana_ui_runtime::view::IntoView;
        let settle = |cx: &mut AppContext, document, rows: &[StableNodeId], width: f32| {
            let mut last = Vec::new();
            for pass in 0..10 {
                lay_out(cx, document, width);
                let now: Vec<_> = rows
                    .iter()
                    .map(|row| {
                        let line = SettingsRow::line_node(cx, *row);
                        let direction = cx.world().node_style(line).unwrap().layout.direction;
                        let bounds = nana_ui_runtime::__framework::world_component_layout_box(
                            cx.world(),
                            *row,
                        )
                        .unwrap();
                        (direction, bounds.width, bounds.height)
                    })
                    .collect();
                assert!(pass < 6 || now == last, "{width}: {last:?} then {now:?}");
                last = now;
            }
            last
        };
        // A row as wide as the area, and one that shares it with another.
        for (share, widths) in [(100.0, 300..360), (50.0, 620..690)] {
            let mut both = [false; 2];
            for filler in (60..460).step_by(24) {
                let document = DocumentId::new(1).unwrap();
                let mut cx = new_context();
                let view = cx
                    .mount_view_root(document, move || {
                        let row = |name: &'static str| {
                            settings_row(name)
                                .hint_placement(HintPlacement::Below)
                                .hint(
                                    "A hint which is long enough to wrap onto several \
                                     lines once a wide control leaves the name only a \
                                     narrow column beside it on the line",
                                )
                                .auto_stack(true)
                                .control(widget(Stack::row(0.0).with_layout(|layout| {
                                    layout.width = Some(Px(184.0));
                                    layout.height = Some(Px(24.0));
                                })))
                        };
                        let filler = Stack::row(0.0).with_layout(move |layout| {
                            layout.height = Some(Px(filler as f32));
                            layout.flex_shrink = Some(0.0);
                        });
                        let scroll =
                            nana_ui_runtime::ScrollView::new(nana_ui_runtime::ScrollAxes::Vertical)
                                .style(Stack::fill_column(0.0).node_style())
                                .clear_scrollbar_lane();
                        widget(scroll)
                            .children(widget(Stack::column(4.0).width(Fill)).children((
                                widget(Stack::column(4.0).width(Percent(share))).children((
                                    row("Interface language"),
                                    row("App volume"),
                                    row("A name long enough to matter"),
                                )),
                                widget(filler),
                            )))
                            .into_any()
                    })
                    .unwrap();
                cx.flush_reactive().unwrap();
                let column = children(&cx, view.roots()[0])[0];
                let rows = children(&cx, children(&cx, column)[0]);
                lay_out(&mut cx, document, 0.0);
                let widening: Vec<_> = widths
                    .clone()
                    .map(|width| settle(&mut cx, document, &rows, width as f32))
                    .collect();
                let mut narrowing: Vec<_> = widths
                    .clone()
                    .rev()
                    .map(|width| settle(&mut cx, document, &rows, width as f32))
                    .collect();
                narrowing.reverse();
                let arranged =
                    |rows: &[Vec<(Option<nana_ui_runtime::FlexDirection>, f32, f32)>]| {
                        let rows = rows.iter().flatten().map(|row| row.0);
                        rows.collect::<Vec<_>>()
                    };
                if share == 100.0 {
                    assert_eq!(arranged(&widening), arranged(&narrowing));
                }
                for (direction, ..) in widening.iter().flatten() {
                    let row = *direction == Some(nana_ui_runtime::FlexDirection::Row);
                    both[usize::from(row)] = true;
                }
            }
            assert_eq!(both, [true; 2], "neither arrangement goes untried");
        }
    }

    const ROW_GAP: f32 = nana_ui_core::space::XS;
}
