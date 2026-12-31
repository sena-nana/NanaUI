//! Named slots of the pane composites, as views:
//!
//! ```ignore
//! widget(SplitPane::new(model)).first(list()).second(detail())
//! widget(PaneSection::new()).header(title()).tabs(tabs()).body(rows())
//! widget(PaneChrome::new())
//!     .tabs(text("main.rs"))
//!     .action(PaneChromeAction::new(PaneChromeActionKind::CloseItem, "关闭").icon(Icons::Close), close())
//!     .body(editor())
//! ```
//!
//! Each composite places its slots in shells of its own when the tree
//! commits (`TypeBehavior::slot_assembler`).

use nana_ui_runtime::view::{El, IntoView};

use crate::{
    PaneChrome, PaneChromeAction, PaneSection, SplitPane, SplitResizeCommitted, SplitSizeChanged,
};

pub trait SplitPaneElExt<K>: Sized {
    /// The first pane (left, or top).
    fn first(self, view: impl IntoView) -> Self;
    /// The second pane (right, or bottom).
    fn second(self, view: impl IntoView) -> Self;
    /// Fired when the sized pane changes width/height during a drag, keyboard
    /// adjustment, or container clamping.
    fn on_size_changed(self, handler: impl FnMut(&SplitSizeChanged) + Send + 'static) -> Self;
    /// Fired when a resize gesture commits (pointer release or keyboard adjustment).
    fn on_resize_committed(
        self,
        handler: impl FnMut(&SplitResizeCommitted) + Send + 'static,
    ) -> Self;
}

impl<K> SplitPaneElExt<K> for El<SplitPane, K> {
    fn first(self, view: impl IntoView) -> Self {
        self.slot(view, |mut pane: SplitPane, content| {
            pane.first = Some(content);
            pane
        })
    }

    fn second(self, view: impl IntoView) -> Self {
        self.slot(view, |mut pane: SplitPane, content| {
            pane.second = Some(content);
            pane
        })
    }

    fn on_size_changed(self, handler: impl FnMut(&SplitSizeChanged) + Send + 'static) -> Self {
        self.on(handler)
    }

    fn on_resize_committed(
        self,
        handler: impl FnMut(&SplitResizeCommitted) + Send + 'static,
    ) -> Self {
        self.on(handler)
    }
}

pub trait PaneSectionElExt<K>: Sized {
    fn header(self, view: impl IntoView) -> Self;
    fn tabs(self, view: impl IntoView) -> Self;
    fn body(self, view: impl IntoView) -> Self;
}

impl<K> PaneSectionElExt<K> for El<PaneSection, K> {
    fn header(self, view: impl IntoView) -> Self {
        self.slot(view, PaneSection::header)
    }

    fn tabs(self, view: impl IntoView) -> Self {
        self.slot(view, PaneSection::tabs)
    }

    fn body(self, view: impl IntoView) -> Self {
        self.slot(view, PaneSection::body)
    }
}

pub trait PaneChromeElExt<K>: Sized {
    /// A header row of the application's own, in place of the one the
    /// chrome makes; the chrome styles it but leaves its children alone.
    fn header(self, view: impl IntoView) -> Self;
    /// The tabs, first in the header row.
    fn tabs(self, view: impl IntoView) -> Self;
    /// An action at the end of the header row: `view` is its control, and
    /// the chrome styles it as `action` says (an icon button when it has an
    /// icon). Actions keep the order they are written in.
    fn action(self, action: PaneChromeAction, view: impl IntoView) -> Self;
    /// The content under the header row.
    fn body(self, view: impl IntoView) -> Self;
}

impl<K> PaneChromeElExt<K> for El<PaneChrome, K> {
    fn header(self, view: impl IntoView) -> Self {
        self.slot(view, PaneChrome::header)
    }

    fn tabs(self, view: impl IntoView) -> Self {
        self.slot(view, PaneChrome::tabs)
    }

    fn action(self, action: PaneChromeAction, view: impl IntoView) -> Self {
        self.slot(view, move |mut chrome: PaneChrome, target| {
            chrome.actions.push(action.target(target));
            chrome
        })
    }

    fn body(self, view: impl IntoView) -> Self {
        self.slot(view, PaneChrome::body)
    }
}
