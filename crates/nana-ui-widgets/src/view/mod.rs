//! Declarative view builders, extension traits, and virtualized lists for widgets.

pub mod controls;
mod each_virtual;

#[doc(hidden)]
pub mod __ext {
    #[cfg(feature = "reorder-list")]
    pub use super::controls::ReorderListElExt;
    pub use super::controls::generated::breadcrumb::ElExt as BreadcrumbElExt;
    pub use super::controls::generated::chip::ElExt as ChipElExt;
    pub use super::controls::generated::color_field::ElExt as ColorFieldElExt;
    pub use super::controls::generated::curve::ElExt as CurveElExt;
    pub use super::controls::generated::media_transport_bar::ElExt as MediaTransportBarElExt;
    pub use super::controls::generated::number_input::ElExt as NumberInputElExt;
    pub use super::controls::generated::range_span::ElExt as RangeSpanElExt;
    pub use super::controls::generated::size_field::ElExt as SizeFieldElExt;
    pub use super::controls::generated::slider::ElExt as SliderElExt;
    pub use super::controls::generated::tree_view::ElExt as TreeViewElExt;
    pub use super::controls::generated::video::ElExt as VideoElExt;
    pub use super::controls::{MediaTransportBarSlotsElExt, ScrubFieldElExt};
}

pub use __ext::*;

pub use controls::{
    breadcrumb, chip, color_field, curve, fields, media_transport_bar, number_input, range_span,
    scrub_field, size_field, slider, tree_view, video,
};
pub use each_virtual::{
    EachVirtual, VirtualItem, VirtualListRef, VirtualSelectionRequest, each_virtual,
    virtual_list_ref,
};
pub use nana_ui_runtime::view::{El, FieldWrite, InteractiveIdle, StyledComponent, widget};
