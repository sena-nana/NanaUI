//! Named slots of the sidebar composites, as views:
//!
//! ```ignore
//! widget(SidebarFrame::new())
//!     .body(
//!         widget(SidebarSection::new("资源").count(2).collapsible(true))
//!             .tools(icon_button(Icons::Add, "新建"))
//!             .children(rows.each(|r| r.id, row)),
//!     )
//!     .footer(settings_button())
//! ```
//!
//! A section builds its own chrome (header, title, count, disclosure, body
//! port) and moves its children into the body ([`SidebarSection::assemble`]).

use nana_ui_runtime::view::{El, IntoView, widget};

use crate::{SidebarFrame, SidebarRow, SidebarSection};

pub trait SidebarSectionElExt<K>: Sized {
    /// Tools shown in the header while it is hovered, in place of the count.
    fn tools(self, view: impl IntoView) -> Self;
}

impl<K> SidebarSectionElExt<K> for El<SidebarSection, K> {
    fn tools(self, view: impl IntoView) -> Self {
        self.slot(view, SidebarSection::tools)
    }
}

pub trait SidebarFrameElExt<K>: Sized {
    /// The fixed top, above the body. Give the slots in the order top,
    /// body, footer: they become the frame's children in the order given.
    fn top(self, view: impl IntoView) -> Self;
    /// The content that scrolls, inside the frame's vertical scrollport.
    fn body(self, view: impl IntoView) -> Self;
    /// The fixed footer, below the body.
    fn footer(self, view: impl IntoView) -> Self;
}

impl<K> SidebarFrameElExt<K> for El<SidebarFrame, K> {
    fn top(self, view: impl IntoView) -> Self {
        self.child_slot(view, SidebarFrame::top)
    }

    fn body(self, view: impl IntoView) -> Self {
        let scroll = widget(SidebarFrame::vertical_body_scroll()).children(view);
        self.child_slot(scroll, SidebarFrame::body)
    }

    fn footer(self, view: impl IntoView) -> Self {
        self.child_slot(view, SidebarFrame::footer)
    }
}

/// Slot builders for [`SidebarRow`] (migrated from `nana-ui-runtime`).
pub trait SidebarRowSlotsElExt<K>: Sized {
    /// Before the label (an icon, a check).
    fn leading(self, view: impl IntoView) -> Self;
    /// In place of the label.
    fn content(self, view: impl IntoView) -> Self;
    /// After the label (a count, a shortcut, a control).
    fn trailing(self, view: impl IntoView) -> Self;
    /// Row tools after the label, shown in place of the trailing slot while
    /// the pointer is on the row or keyboard focus is inside it.
    fn tools(self, view: impl IntoView) -> Self;
}

impl<K> SidebarRowSlotsElExt<K> for El<SidebarRow, K> {
    fn leading(self, view: impl IntoView) -> Self {
        self.child_slot(view, |mut item: SidebarRow, id| {
            item.slots.leading = Some(id);
            item
        })
    }

    fn content(self, view: impl IntoView) -> Self {
        self.child_slot(view, |mut item: SidebarRow, id| {
            item.slots.content = Some(id);
            item
        })
    }

    fn trailing(self, view: impl IntoView) -> Self {
        self.child_slot(view, |mut item: SidebarRow, id| {
            item.slots.trailing = Some(id);
            item
        })
    }

    fn tools(self, view: impl IntoView) -> Self {
        self.child_slot(view, SidebarRow::tools)
    }
}
