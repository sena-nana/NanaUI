//! Declarative element builders, field writers, extension traits, and
//! control inspection/editing hooks for widget components.

use std::sync::Arc;

use nana_ui_core::ContentFit;
use nana_ui_runtime::__framework::FieldText;
use nana_ui_runtime::__framework::hooks::ControlFields;
use nana_ui_runtime::view::{
    El, FieldWrite, InlineContentTarget, InteractiveIdle, IntoProp, IntoView, NodeBindings,
    PropSource, StyledComponent, Writable, widget,
};
use nana_ui_runtime::{
    Activate, Entity, InlineContent, MediaTimeMapping, NodeStyle, NumberChanged, NumberSubmitted,
    RangeChanged, RangeInput, TextureSlotName, TreeNode,
};

use crate::{
    Breadcrumb, BreadcrumbEvent, BreadcrumbItem, Chip, ColorChanged, ColorField, ColorSubmitted,
    CurveChanged, CurveField, CurveInput, MediaTransportBar, MediaTransportDensity,
    MediaTransportEvent, MediaTransportIcons, MediaTransportPlacement, NumberInput, RangeField,
    RangeMarker, RangeSpanChanged, RangeSpanEntered, RangeSpanField, RangeSpanInput,
    RangeSpanOrientation, RangeSpanThumb, RangeTick, ScrubChanged, ScrubDragging, ScrubField,
    ScrubInput, SizeField, SizeFieldChanged, SizeFieldSubmitted, SizePreset, TreeSelection,
    TreeSelectionRequested, TreeView, Video,
};

macro_rules! controls {
    ($(
        $tag:ident => $function:ident ($($argument:ident: $kind:ident),*) $([$($flag:ident),*])? for $component:ident {
            $($field:ident: $ty:ty = $write:ident),* $(,)?
        }
        $(on { $($on:ident: $on_event:ident),* $(,)? })?
        $(with { $($with:ident: $with_event:ident),* $(,)? })?
        $(model $model:ident: $model_ty:ty => $model_event:ident |$event:ident| $from_event:expr)?
        ;
    )*) => {
        pub mod generated {
            use super::*;

            $(
            #[allow(non_camel_case_types)]
            pub mod $function {
                use super::*;

                $(
                    pub struct $field;
                )*

                pub trait ElExt<K>: Sized {
                    $(
                        fn $field(self, value: impl IntoProp<$ty>) -> Self;
                    )*
                    $(
                        fn model(self, value: impl Writable<$model_ty>) -> Self;
                    )?
                    $($(
                        fn $on(self, handler: impl FnMut() + Send + 'static) -> Self;
                    )*)?
                    $($(
                        fn $with(self, handler: impl FnMut(&$with_event) + Send + 'static) -> Self;
                    )*)?
                }

                impl<K> ElExt<K> for El<$component, K> {
                    $(
                        #[track_caller]
                        fn $field(self, __value: impl IntoProp<$ty>) -> Self {
                            self.prop::<$ty, $field>(__value)
                        }
                    )*
                    $(
                        #[track_caller]
                        fn model(self, __value: impl Writable<$model_ty>) -> Self {
                            self.$model(__value)
                                .on(move |$event: &$model_event| __value.write_back($from_event))
                        }
                    )?
                    $($(
                        fn $on(self, mut handler: impl FnMut() + Send + 'static) -> Self {
                            self.on(move |_: &$on_event| handler())
                        }
                    )*)?
                    $($(
                        fn $with(self, handler: impl FnMut(&$with_event) + Send + 'static) -> Self {
                            self.on(handler)
                        }
                    )*)?
                }
            }
            )*
        }

        $(
        $(
            impl FieldWrite<$component, $ty> for generated::$function::$field {
                const FIELD: &'static str = concat!(stringify!($component), ".", stringify!($field));

                fn write(target: &mut $component, value: $ty) {
                    controls!(@write $write target, value, $field)
                }

                fn differs(target: &$component, value: &$ty) -> bool {
                    controls!(@differs $write target, value, $field)
                }
            }
        )*

        impl StyledComponent for $component {
            fn node_style(&self) -> &NodeStyle {
                &self.style
            }

            fn node_style_mut(&mut self) -> &mut NodeStyle {
                &mut self.style
            }
        }
        )*
    };
    (@write inline $target:ident, $value:ident, $field:ident) => {
        *$target = $target.clone().content($value)
    };
    (@differs inline $target:ident, $value:ident, $field:ident) => {
        *$target != $target.clone().content($value.clone())
    };
    (@write set $target:ident, $value:ident, $field:ident) => {
        $target.$field = $value
    };
    (@differs set $target:ident, $value:ident, $field:ident) => {
        $target.$field != *$value
    };
    (@write name $target:ident, $value:ident, $field:ident) => {
        $target.$field = $value
    };
    (@differs name $target:ident, $value:ident, $field:ident) => {
        $target.$field != *$value
    };
    (@write assign $target:ident, $value:ident, $field:ident) => {{
        if $target.state.value != $target.formatted_value() {
            $target.restore_value($value);
        } else if $target.assign($value) {
            $target.state.selection =
                nana_ui_runtime::TextSelection::caret($target.state.value.len());
        }
    }};
    (@differs assign $target:ident, $value:ident, $field:ident) => {
        $target.$field() != *$value
    };
    (@write clamp $target:ident, $value:ident, $field:ident) => {{
        if $target.dragging.is_none() && !$target.editing {
            $target.place($value);
        }
    }};
    (@differs clamp $target:ident, $value:ident, $field:ident) => {
        $target.dragging.is_none() && !$target.editing && $target.places(*$value)
    };
    (@write minimum $target:ident, $value:ident, $field:ident) => {
        $target.place_minimum($value)
    };
    (@differs minimum $target:ident, $value:ident, $field:ident) => {
        $target.places_minimum(*$value)
    };
    (@write maximum $target:ident, $value:ident, $field:ident) => {
        $target.place_maximum($value)
    };
    (@differs maximum $target:ident, $value:ident, $field:ident) => {
        $target.places_maximum(*$value)
    };
    (@write span_low $target:ident, $value:ident, $field:ident) => {
        $target.assign(RangeSpanThumb::Low, $value)
    };
    (@differs span_low $target:ident, $value:ident, $field:ident) => {
        $target.assigns(RangeSpanThumb::Low, *$value)
    };
    (@write span_high $target:ident, $value:ident, $field:ident) => {
        $target.assign(RangeSpanThumb::High, $value)
    };
    (@differs span_high $target:ident, $value:ident, $field:ident) => {
        $target.assigns(RangeSpanThumb::High, *$value)
    };
    (@write span $target:ident, $value:ident, $field:ident) => {
        $target.set_span($value.0, $value.1)
    };
    (@differs span $target:ident, $value:ident, $field:ident) => {{
        let mut next = $target.clone();
        next.set_span($value.0, $value.1);
        *$target != next
    }};
    (@write curve $target:ident, $value:ident, $field:ident) => {{
        if $target.dragging.is_none() {
            $target.set_values($value);
        }
    }};
    (@differs curve $target:ident, $value:ident, $field:ident) => {
        $target.dragging.is_none() && $target.values != $target.quantized($value)
    };
    (@write color_value $target:ident, $value:ident, $field:ident) => {{
        if !$target.opened {
            *$target = $target.clone().$field($value);
        }
    }};
    (@differs color_value $target:ident, $value:ident, $field:ident) => {
        !$target.opened && $target.$field != *$value
    };
    (@write builder $target:ident, $value:ident, $field:ident) => {
        *$target = $target.clone().$field($value)
    };
    (@differs builder $target:ident, $value:ident, $field:ident) => {
        $target.$field != *$value
    };
}

nana_ui_view_schema::for_each_widget_control!(controls);

impl InlineContentTarget for Chip {
    fn set_inline_content(&mut self, content: InlineContent) {
        *self = self.clone().content(content);
    }

    fn inline_content_differs(&self, content: &InlineContent) -> bool {
        *self != self.clone().content(content.clone())
    }
}

macro_rules! widget_const_props {
    ($($ty:ty),* $(,)?) => {$(
        impl IntoProp<$ty> for $ty {
            fn bind_field<C: 'static, W: FieldWrite<C, $ty> + 'static>(
                self,
                target: &mut C,
                _: &mut NodeBindings<C>,
                _: &'static std::panic::Location<'static>,
            ) {
                W::write(target, self);
            }

            fn into_source(self) -> PropSource<$ty> {
                PropSource::Const(self)
            }
        }
    )*};
}

widget_const_props!(
    RangeSpanOrientation,
    MediaTransportDensity,
    MediaTransportPlacement,
    MediaTransportIcons,
);

#[cfg(feature = "reorder-list")]
widget_const_props!(crate::ReorderAccepts);

#[track_caller]
pub fn slider(minimum: f64, maximum: f64, step: f64) -> El<RangeField> {
    widget(RangeField::new(minimum, minimum, maximum, step))
}

#[track_caller]
pub fn range_span(minimum: f64, maximum: f64, step: f64) -> El<RangeSpanField> {
    widget(RangeSpanField::new(
        minimum, maximum, minimum, maximum, step,
    ))
}

#[track_caller]
pub fn curve(step: f64) -> El<CurveField> {
    widget(CurveField::new(Vec::new(), step))
}

#[track_caller]
pub fn number_input() -> El<NumberInput> {
    widget(NumberInput::new(0.0))
}

#[track_caller]
pub fn chip(label: impl IntoProp<Arc<str>>) -> El<Chip> {
    use generated::chip::ElExt as _;
    widget(Chip::new("")).label(label)
}

#[track_caller]
pub fn tree_view() -> El<TreeView> {
    widget(TreeView::new(Vec::new()))
}

#[track_caller]
pub fn size_field() -> El<SizeField> {
    widget(SizeField::new([0.0, 0.0]))
}

#[track_caller]
pub fn color_field() -> El<ColorField> {
    widget(ColorField::new([0.0, 0.0, 0.0, 1.0]))
}

#[track_caller]
pub fn scrub_field(value: f64) -> El<ScrubField> {
    widget(ScrubField::new(value))
}

#[track_caller]
pub fn breadcrumb() -> El<Breadcrumb> {
    widget(Breadcrumb::new())
}

#[track_caller]
pub fn video() -> El<Video> {
    widget(Video::new(""))
}

#[track_caller]
pub fn media_transport_bar() -> El<MediaTransportBar> {
    widget(MediaTransportBar::new())
}

pub trait MediaTransportBarSlotsElExt<K>: Sized {
    fn leading(self, view: impl IntoView) -> Self;
    fn trailing(self, view: impl IntoView) -> Self;
    fn secondary(self, view: impl IntoView) -> Self;
    fn settings(self, view: impl IntoView) -> Self;
}

impl<K> MediaTransportBarSlotsElExt<K> for El<MediaTransportBar, K> {
    fn leading(self, view: impl IntoView) -> Self {
        self.slot(view, MediaTransportBar::leading_content)
    }

    fn trailing(self, view: impl IntoView) -> Self {
        self.slot(view, MediaTransportBar::trailing_content)
    }

    fn secondary(self, view: impl IntoView) -> Self {
        self.slot(view, MediaTransportBar::secondary_content)
    }

    fn settings(self, view: impl IntoView) -> Self {
        self.slot(view, MediaTransportBar::settings_content)
    }
}

pub mod fields {
    pub use super::generated::*;

    #[doc(hidden)]
    pub mod __el {
        pub use super::__el_public::*;
    }

    #[doc(hidden)]
    pub mod __el_public {
        use std::sync::Arc;

        use nana_ui_runtime::view::{El, IntoProp};

        use crate::{Breadcrumb, MediaTransportBar, Video};

        #[track_caller]
        pub fn breadcrumb() -> El<Breadcrumb> {
            super::super::breadcrumb()
        }

        #[track_caller]
        pub fn video() -> El<Video> {
            super::super::video()
        }

        #[track_caller]
        pub fn media_transport_bar() -> El<MediaTransportBar> {
            super::super::media_transport_bar()
        }

        #[track_caller]
        pub fn slider(minimum: f64, maximum: f64, step: f64) -> El<crate::RangeField> {
            super::super::slider(minimum, maximum, step)
        }

        #[track_caller]
        pub fn range_span(minimum: f64, maximum: f64, step: f64) -> El<crate::RangeSpanField> {
            super::super::range_span(minimum, maximum, step)
        }

        #[track_caller]
        pub fn curve(step: f64) -> El<crate::CurveField> {
            super::super::curve(step)
        }

        #[track_caller]
        pub fn number_input() -> El<crate::NumberInput> {
            super::super::number_input()
        }

        #[track_caller]
        pub fn chip(label: impl IntoProp<Arc<str>>) -> El<crate::Chip> {
            super::super::chip(label)
        }

        #[track_caller]
        pub fn tree_view() -> El<crate::TreeView> {
            super::super::tree_view()
        }

        #[track_caller]
        pub fn size_field() -> El<crate::SizeField> {
            super::super::size_field()
        }

        #[track_caller]
        pub fn color_field() -> El<crate::ColorField> {
            super::super::color_field()
        }

        #[track_caller]
        pub fn scrub_field(value: f64) -> El<crate::ScrubField> {
            super::super::scrub_field(value)
        }
    }

    #[allow(non_camel_case_types)]
    pub mod scrub_field {
        pub struct value;
        pub struct continuous;
        pub struct mixed;
        pub struct label;
        pub struct unit;
        pub struct disabled;
    }

    #[cfg(feature = "reorder-list")]
    #[allow(non_camel_case_types)]
    pub mod reorder_list {
        pub struct label;
        pub struct items;
        pub struct drop_zone;
        pub struct transfer_group;
        pub struct accepts_root;
        pub struct reorder;
    }
}

impl InteractiveIdle for RangeField {
    fn is_idle(&self) -> bool {
        self.dragging.is_none() && !self.editing
    }
}

impl InteractiveIdle for RangeSpanField {
    fn is_idle(&self) -> bool {
        self.dragging.is_none()
    }
}

impl InteractiveIdle for CurveField {
    fn is_idle(&self) -> bool {
        self.dragging.is_none()
    }
}

impl InteractiveIdle for ColorField {
    fn is_idle(&self) -> bool {
        !self.opened
    }
}

impl InteractiveIdle for NumberInput {
    fn is_idle(&self) -> bool {
        self.state.value == self.formatted_value()
    }
}

impl InteractiveIdle for ScrubField {
    fn is_idle(&self) -> bool {
        self.drag.is_none() && !self.editing
    }
}

impl StyledComponent for ScrubField {
    fn node_style(&self) -> &NodeStyle {
        &self.style
    }

    fn node_style_mut(&mut self) -> &mut NodeStyle {
        &mut self.style
    }
}

impl FieldWrite<ScrubField, f64> for fields::scrub_field::value {
    const FIELD: &'static str = "ScrubField.value";

    fn write(target: &mut ScrubField, value: f64) {
        if target.drag.is_none() && !target.editing {
            target.value = target.normalize(value);
        }
    }

    fn differs(target: &ScrubField, value: &f64) -> bool {
        target.drag.is_none() && !target.editing && target.value != target.normalize(*value)
    }
}

impl FieldWrite<ScrubField, bool> for fields::scrub_field::continuous {
    const FIELD: &'static str = "ScrubField.continuous";

    fn write(target: &mut ScrubField, value: bool) {
        target.continuous = value;
    }

    fn differs(target: &ScrubField, value: &bool) -> bool {
        target.continuous != *value
    }
}

impl FieldWrite<ScrubField, bool> for fields::scrub_field::mixed {
    const FIELD: &'static str = "ScrubField.mixed";

    fn write(target: &mut ScrubField, value: bool) {
        target.mixed = value;
    }

    fn differs(target: &ScrubField, value: &bool) -> bool {
        target.mixed != *value
    }
}

impl FieldWrite<ScrubField, Option<Arc<str>>> for fields::scrub_field::label {
    const FIELD: &'static str = "ScrubField.label";

    fn write(target: &mut ScrubField, value: Option<Arc<str>>) {
        target.label = value;
    }

    fn differs(target: &ScrubField, value: &Option<Arc<str>>) -> bool {
        target.label != *value
    }
}

impl FieldWrite<ScrubField, Option<Arc<str>>> for fields::scrub_field::unit {
    const FIELD: &'static str = "ScrubField.unit";

    fn write(target: &mut ScrubField, value: Option<Arc<str>>) {
        target.unit = value;
    }

    fn differs(target: &ScrubField, value: &Option<Arc<str>>) -> bool {
        target.unit != *value
    }
}

impl FieldWrite<ScrubField, bool> for fields::scrub_field::disabled {
    const FIELD: &'static str = "ScrubField.disabled";

    fn write(target: &mut ScrubField, value: bool) {
        target.disabled = value;
    }

    fn differs(target: &ScrubField, value: &bool) -> bool {
        target.disabled != *value
    }
}

pub trait ScrubFieldElExt<K>: Sized {
    fn value(self, value: impl IntoProp<f64>) -> Self;
    fn continuous(self, value: impl IntoProp<bool>) -> Self;
    fn mixed(self, value: impl IntoProp<bool>) -> Self;
    fn label(self, value: impl IntoProp<Option<Arc<str>>>) -> Self;
    fn unit(self, value: impl IntoProp<Option<Arc<str>>>) -> Self;
    fn disabled(self, value: impl IntoProp<bool>) -> Self;
    fn model(self, value: impl Writable<f64>) -> Self;
    fn on_input(self, handler: impl FnMut(&ScrubInput) + Send + 'static) -> Self;
    fn on_change(self, handler: impl FnMut(&ScrubChanged) + Send + 'static) -> Self;
    fn on_dragging(self, handler: impl FnMut(&ScrubDragging) + Send + 'static) -> Self;
}

impl<K> ScrubFieldElExt<K> for El<ScrubField, K> {
    #[track_caller]
    fn value(self, value: impl IntoProp<f64>) -> Self {
        self.prop::<f64, fields::scrub_field::value>(value)
    }

    #[track_caller]
    fn continuous(self, value: impl IntoProp<bool>) -> Self {
        self.prop::<bool, fields::scrub_field::continuous>(value)
    }

    #[track_caller]
    fn mixed(self, value: impl IntoProp<bool>) -> Self {
        self.prop::<bool, fields::scrub_field::mixed>(value)
    }

    #[track_caller]
    fn label(self, value: impl IntoProp<Option<Arc<str>>>) -> Self {
        self.prop::<Option<Arc<str>>, fields::scrub_field::label>(value)
    }

    #[track_caller]
    fn unit(self, value: impl IntoProp<Option<Arc<str>>>) -> Self {
        self.prop::<Option<Arc<str>>, fields::scrub_field::unit>(value)
    }

    #[track_caller]
    fn disabled(self, value: impl IntoProp<bool>) -> Self {
        self.prop::<bool, fields::scrub_field::disabled>(value)
    }

    #[track_caller]
    fn model(self, value: impl Writable<f64>) -> Self {
        self.value(value)
            .on(move |event: &ScrubChanged| value.write_back(event.value))
    }

    fn on_input(self, handler: impl FnMut(&ScrubInput) + Send + 'static) -> Self {
        self.on(handler)
    }

    fn on_change(self, handler: impl FnMut(&ScrubChanged) + Send + 'static) -> Self {
        self.on(handler)
    }

    fn on_dragging(self, handler: impl FnMut(&ScrubDragging) + Send + 'static) -> Self {
        self.on(handler)
    }
}

#[cfg(feature = "reorder-list")]
impl FieldWrite<crate::ReorderList, Option<Arc<str>>> for fields::reorder_list::label {
    const FIELD: &'static str = "ReorderList.label";

    fn write(target: &mut crate::ReorderList, label: Option<Arc<str>>) {
        if target.label != label {
            target.label = label;
        }
    }

    fn differs(target: &crate::ReorderList, label: &Option<Arc<str>>) -> bool {
        target.label != *label
    }
}

#[cfg(feature = "reorder-list")]
pub trait ReorderListElExt<K>: Sized {
    fn label(self, value: impl IntoProp<Option<Arc<str>>>) -> Self;
}

#[cfg(feature = "reorder-list")]
impl<K> ReorderListElExt<K> for El<crate::ReorderList, K> {
    #[track_caller]
    fn label(self, value: impl IntoProp<Option<Arc<str>>>) -> Self {
        self.prop::<Option<Arc<str>>, fields::reorder_list::label>(value)
    }
}

#[cfg(feature = "reorder-list")]
impl FieldWrite<crate::ReorderList, Vec<crate::ReorderItem>> for fields::reorder_list::items {
    const FIELD: &'static str = "ReorderList.items";

    fn write(target: &mut crate::ReorderList, items: Vec<crate::ReorderItem>) {
        if target.items != items {
            target.items = items;
        }
    }

    fn differs(target: &crate::ReorderList, items: &Vec<crate::ReorderItem>) -> bool {
        target.items != *items
    }
}

#[cfg(feature = "reorder-list")]
impl FieldWrite<crate::ReorderList, Option<nana_ui_runtime::StableNodeId>>
    for fields::reorder_list::drop_zone
{
    const FIELD: &'static str = "ReorderList.drop_zone";

    fn write(target: &mut crate::ReorderList, zone: Option<nana_ui_runtime::StableNodeId>) {
        if target.drop_zone != zone {
            target.drop_zone = zone;
        }
    }

    fn differs(target: &crate::ReorderList, zone: &Option<nana_ui_runtime::StableNodeId>) -> bool {
        target.drop_zone != *zone
    }
}

#[cfg(feature = "reorder-list")]
impl FieldWrite<crate::ReorderList, Option<Arc<str>>> for fields::reorder_list::transfer_group {
    const FIELD: &'static str = "ReorderList.transfer_group";

    fn write(target: &mut crate::ReorderList, group: Option<Arc<str>>) {
        if target.transfer_group != group {
            target.transfer_group = group;
        }
    }

    fn differs(target: &crate::ReorderList, group: &Option<Arc<str>>) -> bool {
        target.transfer_group != *group
    }
}

#[cfg(feature = "reorder-list")]
impl FieldWrite<crate::ReorderList, crate::ReorderAccepts> for fields::reorder_list::accepts_root {
    const FIELD: &'static str = "ReorderList.accepts_root";

    fn write(target: &mut crate::ReorderList, accepts: crate::ReorderAccepts) {
        if target.accepts_root != accepts {
            target.accepts_root = accepts;
        }
    }

    fn differs(target: &crate::ReorderList, accepts: &crate::ReorderAccepts) -> bool {
        target.accepts_root != *accepts
    }
}

#[cfg(feature = "reorder-list")]
impl FieldWrite<crate::ReorderList, bool> for fields::reorder_list::reorder {
    const FIELD: &'static str = "ReorderList.reorder";

    fn write(target: &mut crate::ReorderList, reorder: bool) {
        if target.reorder != reorder {
            target.reorder = reorder;
        }
    }

    fn differs(target: &crate::ReorderList, reorder: &bool) -> bool {
        target.reorder != *reorder
    }
}

#[cfg(feature = "reorder-list")]
impl StyledComponent for crate::ReorderList {
    fn node_style(&self) -> &NodeStyle {
        &self.style
    }

    fn node_style_mut(&mut self) -> &mut NodeStyle {
        &mut self.style
    }
}

trait WidgetFieldText: Sized {
    fn parse_field(text: &str) -> Result<Self, String>;
}

macro_rules! delegate_field_text {
    ($($ty:ty),* $(,)?) => {$(
        impl WidgetFieldText for $ty {
            fn parse_field(text: &str) -> Result<Self, String> {
                <$ty as FieldText>::parse(text)
            }
        }
    )*};
}

delegate_field_text!(
    InlineContent,
    String,
    Arc<str>,
    TextureSlotName,
    Option<TextureSlotName>,
    Option<Arc<str>>,
    bool,
    f64,
    f32,
    Option<usize>,
    Option<f64>,
    Option<f32>,
    Option<(u32, u32)>,
    (f64, f64),
    Option<(f64, f64)>,
    Vec<f64>,
    Vec<Arc<str>>,
    u16,
    u64,
    Option<bool>,
    Option<(f32, f32)>,
);

macro_rules! widget_edited_in_code {
    ($($ty:ty),* $(,)?) => {$(
        impl WidgetFieldText for $ty {
            fn parse_field(_: &str) -> Result<Self, String> {
                Err(concat!("`", stringify!($ty), "` is edited in code, not as text").into())
            }
        }
    )*};
}

widget_edited_in_code!(
    RangeSpanOrientation,
    Arc<[RangeTick]>,
    [f32; 4],
    [f64; 2],
    Vec<SizePreset>,
    Vec<nana_ui_runtime::TreeNode<Arc<str>>>,
    TreeSelection,
    Option<MediaTimeMapping>,
    Vec<BreadcrumbItem>,
    Arc<[RangeMarker]>,
    MediaTransportDensity,
    MediaTransportPlacement,
    MediaTransportIcons,
    Option<nana_ui_runtime::NodePainter>,
    ContentFit,
    nana_ui_core::ControlSize,
);

macro_rules! control_fields {
    ($(
        $tag:ident => $function:ident ($($argument:ident: $kind:ident),*) $([$($flag:ident),*])? for $component:ident {
            $($field:ident: $ty:ty = $write:ident),* $(,)?
        }
        $(on { $($on:ident: $on_event:ident),* $(,)? })?
        $(with { $($with:ident: $with_event:ident),* $(,)? })?
        $(model $model:ident: $model_ty:ty => $model_event:ident |$event:ident| $from_event:expr)?
        ;
    )*) => {
        /// Each control's fields as text, one static per type so a program
        /// links those of the types it creates ([`TypeBehavior::control`]).
        ///
        /// [`TypeBehavior::control`]: nana_ui_runtime::scene_contract::TypeBehavior::control
        #[allow(non_upper_case_globals)]
        pub(crate) mod control_fields {
            use super::*;

            $(
            pub(crate) static $component: ControlFields = ControlFields {
                inspect: |view| {
                    let control = view.downcast_ref::<super::$component>()?;
                    let _ = control;
                    Some((
                        stringify!($tag),
                        vec![$((
                            stringify!($field),
                            format!("{:?}", control_fields!(@read $write control, $field)),
                        )),*],
                    ))
                },
                edit: |cx, node, field, text| {
                    if !nana_ui_runtime::__framework::cx_view_is::<super::$component>(cx, node) {
                        return None;
                    }
                    Some(match field {
                        $(stringify!($field) => <$ty as WidgetFieldText>::parse_field(text).and_then(|value| {
                            cx.update_component(Entity::<super::$component>::from_stable_id(node), |control, _| {
                                <generated::$function::$field as FieldWrite<super::$component, $ty>>::write(control, value)
                            })
                            .map_err(|error| error.to_string())
                        }),)*
                        other => Err(format!(
                            "`<{}>` has no field `{other}`",
                            stringify!($tag)
                        )),
                    })
                },
            };
            )*
        }

        #[cfg(test)]
        #[test]
        fn every_control_of_the_table_carries_its_fields() {
            use nana_ui_runtime::ComponentView;
            $(
            let control = <$component as ComponentView>::BEHAVIOR
                .control
                .expect(concat!(stringify!($component), "::BEHAVIOR names its control fields"));
            assert!(std::ptr::eq(control, &control_fields::$component));
            )*
        }
    };
    (@read inline $control:ident, $field:ident) => { &$control.content };
    (@read set $control:ident, $field:ident) => { &$control.$field };
    (@read name $control:ident, $field:ident) => { &$control.$field };
    (@read assign $control:ident, $field:ident) => { $control.$field() };
    (@read clamp $control:ident, $field:ident) => { &$control.$field };
    (@read minimum $control:ident, $field:ident) => { &$control.$field };
    (@read maximum $control:ident, $field:ident) => { &$control.$field };
    (@read span_low $control:ident, $field:ident) => { &$control.low };
    (@read span_high $control:ident, $field:ident) => { &$control.high };
    (@read span $control:ident, $field:ident) => { &($control.low, $control.high) };
    (@read curve $control:ident, $field:ident) => { &$control.values };
    (@read color_value $control:ident, $field:ident) => { &$control.$field };
    (@read builder $control:ident, $field:ident) => { &$control.$field };
}

nana_ui_view_schema::for_each_widget_control!(control_fields);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{RangeSpanElExt, SliderElExt, chip, range_span, slider};
    use nana_ui_runtime::view::{icon, inline_pieces, signal};
    use nana_ui_runtime::{AppContext, DocumentId, Icons};

    #[test]
    fn widget_enum_const_prop_and_chip_inline_target_mount() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let mounted = cx
            .mount_view_root(document, || {
                range_span(0.0, 1.0, 0.1).orientation(RangeSpanOrientation::Vertical)
            })
            .unwrap();
        let span = mounted.root::<RangeSpanField>().unwrap();
        assert_eq!(
            cx.read(span, |f| f.orientation).unwrap(),
            RangeSpanOrientation::Vertical
        );

        let chip_mounted = cx
            .mount_view_root(document, || {
                chip("").inline_children(inline_pieces().child(icon(Icons::Add)).text("Tag"))
            })
            .unwrap();
        let chip_entity = chip_mounted.root::<Chip>().unwrap();
        assert_eq!(
            cx.read(chip_entity, |c| c.label.to_string()).unwrap(),
            "\u{fffc}Tag"
        );
    }

    /// Every order three things can arrive in.
    const ORDERS: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];

    #[test]
    fn a_slider_s_ends_and_value_land_the_same_in_any_order() {
        for order in ORDERS {
            let mut cx = AppContext::new();
            let document = DocumentId::new(1).unwrap();
            let ends = [signal(0.0_f64), signal(100.0_f64), signal(50.0_f64)];
            let mounted = cx
                .mount_view_root(document, move || {
                    slider(0.0, 1.0, 1.0)
                        .value(ends[2])
                        .minimum(ends[0])
                        .maximum(ends[1])
                })
                .unwrap();
            let range = mounted.root::<RangeField>().unwrap();
            let read = |cx: &AppContext| {
                cx.read(range, |range| (range.minimum, range.maximum, range.value))
                    .unwrap()
            };
            assert_eq!(read(&cx), (0.0, 100.0, 50.0));
            // The new minimum is past the old maximum, and the new value past
            // both; each lands in a flush of its own.
            for at in order {
                ends[at].set([200.0, 300.0, 250.0][at]);
                cx.flush_reactive().unwrap();
                let (minimum, maximum, value) = read(&cx);
                assert!(minimum <= value && value <= maximum, "{order:?}");
            }
            assert_eq!(read(&cx), (200.0, 300.0, 250.0), "{order:?}");
        }
    }

    #[test]
    fn a_slider_s_value_comes_back_as_its_range_grows_unless_the_user_moved_it() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let maximum = signal(0.0_f64);
        let mounted = cx
            .mount_view_root(document, move || {
                slider(0.0, 1.0, 1.0).maximum(maximum).value(80.0)
            })
            .unwrap();
        let range = mounted.root::<RangeField>().unwrap();
        let value = |cx: &AppContext| cx.read(range, |range| range.value).unwrap();
        // Nothing to run along yet: an empty range draws at its start.
        assert_eq!(value(&cx), 0.0);
        assert_eq!(cx.read(range, RangeField::ratio).unwrap(), 0.0);
        maximum.set(100.0);
        cx.flush_reactive().unwrap();
        assert_eq!(value(&cx), 80.0);
        RangeField::set_value(&mut cx, range, 30.0).unwrap();
        maximum.set(200.0);
        cx.flush_reactive().unwrap();
        assert_eq!(value(&cx), 30.0);
        maximum.set(f64::NAN);
        cx.flush_reactive().unwrap();
        assert_eq!(cx.read(range, |range| range.maximum).unwrap(), 200.0);
    }

    /// The range shrinks under a held thumb: cancelling puts it back as far as
    /// the range now goes, and the pair the application asked for is there
    /// again once the range has room.
    #[test]
    fn a_range_span_cancelled_after_its_ends_moved_stays_in_range() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let maximum = signal(100.0_f64);
        let mounted = cx
            .mount_view_root(document, move || {
                range_span(0.0, 100.0, 1.0)
                    .span((20.0_f64, 80.0_f64))
                    .maximum(maximum)
            })
            .unwrap();
        let field = mounted.root::<RangeSpanField>().unwrap();
        cx.layout_document(document, nana_ui_runtime::LayoutViewport::new(300.0, 40.0))
            .unwrap();
        let pair = |cx: &AppContext| cx.read(field, |field| (field.low, field.high)).unwrap();
        let drag = |cx: &mut AppContext, from: f32, to: f32| {
            RangeSpanField::begin_drag(cx, document, 1, field.stable_id(), from, 10.0).unwrap();
            RangeSpanField::update_drag(cx, document, 1, to, 10.0).unwrap();
        };
        drag(&mut cx, 295.0, 200.0);
        assert!(pair(&cx).1 < 80.0);
        maximum.set(50.0);
        cx.flush_reactive().unwrap();
        RangeSpanField::end_drag(&mut cx, document, 1, true).unwrap();
        assert_eq!(pair(&cx), (20.0, 50.0));
        maximum.set(100.0);
        cx.flush_reactive().unwrap();
        assert_eq!(pair(&cx), (20.0, 80.0));
    }

    #[test]
    fn moving_one_thumb_keeps_what_was_asked_of_the_other() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let maximum = signal(50.0_f64);
        let mounted = cx
            .mount_view_root(document, move || {
                range_span(0.0, 100.0, 1.0)
                    .span((20.0_f64, 80.0_f64))
                    .maximum(maximum)
            })
            .unwrap();
        let field = mounted.root::<RangeSpanField>().unwrap();
        RangeSpanField::set_thumb(&mut cx, field, RangeSpanThumb::Low, 10.0).unwrap();
        maximum.set(100.0);
        cx.flush_reactive().unwrap();
        assert_eq!(
            cx.read(field, |field| (field.low, field.high)).unwrap(),
            (10.0, 80.0)
        );
    }

    /// A press that takes a slider's thumb is the slider's.
    #[test]
    fn a_slider_keeps_its_press_from_a_listener_around_it() {
        use nana_ui_runtime::view::{column, entity_ref, with_refs};
        use std::sync::atomic::{AtomicU32, Ordering};
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let heard = std::sync::Arc::new(AtomicU32::new(0));
        let count = std::sync::Arc::clone(&heard);
        let (_view, range) = cx
            .mount_view_root(document, move || {
                let range = entity_ref::<RangeField>();
                with_refs(
                    column()
                        .children((slider(0.0, 100.0, 1.0).entity_ref(range),))
                        .on(move |_: &nana_ui_runtime::PointerPressed| {
                            count.fetch_add(1, Ordering::Relaxed);
                        }),
                    range,
                )
            })
            .unwrap();
        cx.layout_document(document, nana_ui_runtime::LayoutViewport::new(300.0, 40.0))
            .unwrap();
        let mut input = nana_ui_runtime::HeadlessInput::bind(&mut cx, document);
        let bounds = cx.world().layout_box(range.stable_id()).unwrap();
        let press = nana_ui_input::PointerInput::mouse(
            nana_ui_input::PointerPhase::Down,
            bounds.x + bounds.width / 2.0,
            bounds.y + bounds.height / 2.0,
        );
        input
            .route(&mut cx, nana_ui_input::InputPayload::Pointer(press))
            .unwrap();
        assert!(cx.read(range, |range| range.value).unwrap() > 0.0);
        assert_eq!(heard.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_range_span_s_ends_and_pair_land_the_same_in_any_order() {
        for order in ORDERS {
            let mut cx = AppContext::new();
            let document = DocumentId::new(1).unwrap();
            let ends = [signal(0.0_f64), signal(10.0_f64)];
            let pair = signal((2.0_f64, 8.0_f64));
            let mounted = cx
                .mount_view_root(document, move || {
                    range_span(0.0, 1.0, 1.0)
                        .span(pair)
                        .minimum(ends[0])
                        .maximum(ends[1])
                })
                .unwrap();
            let field = mounted.root::<RangeSpanField>().unwrap();
            let read = |cx: &AppContext| {
                cx.read(field, |field| {
                    (field.minimum, field.maximum, field.low, field.high)
                })
                .unwrap()
            };
            assert_eq!(read(&cx), (0.0, 10.0, 2.0, 8.0));
            for at in order {
                match at {
                    2 => pair.set((25.0, 28.0)),
                    end => ends[end].set([20.0, 30.0][end]),
                }
                cx.flush_reactive().unwrap();
                let (minimum, maximum, low, high) = read(&cx);
                assert!(
                    minimum <= low && low <= high && high <= maximum,
                    "{order:?}"
                );
            }
            assert_eq!(read(&cx), (20.0, 30.0, 25.0, 28.0), "{order:?}");
        }
    }
}
