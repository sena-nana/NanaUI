//! Named slots of the shell composites, as views:
//!
//! ```ignore
//! widget(DesktopShell::from_model(model).title("Gallery"))
//!     .title_trailing(row().gap(6.0).children((search, theme)))
//!     .navigation(sidebar())
//!     .primary(page())
//! ```
//!
//! `AppShell`'s title bar, body and overlay and a `Workspace`'s regions are
//! slots the same way.
//!
//! Each slot is built before the shell and placed by its assembler once the
//! tree commits (`TypeBehavior::slot_assembler`), so a view never calls
//! `assemble_desktop_shell`. A slot's node stays for the view's life: what
//! changes inside it is a `when` / `each` / `dynamic` there, and whether a
//! region shows is the workspace model's.

use nana_ui_runtime::view::{El, IntoView};

use crate::{AppShell, AppTitleBar, DesktopShell, RegionId, Workspace};

pub trait DesktopShellElExt<K>: Sized {
    fn title_leading(self, view: impl IntoView) -> Self;
    fn title_center(self, view: impl IntoView) -> Self;
    fn title_trailing(self, view: impl IntoView) -> Self;
    fn primary(self, view: impl IntoView) -> Self;
    fn navigation(self, view: impl IntoView) -> Self;
    fn navigation_footer(self, view: impl IntoView) -> Self;
    /// See [`DesktopShell::inspector`].
    fn inspector(self, view: impl IntoView) -> Self;
    fn bottom(self, view: impl IntoView) -> Self;
    /// See [`DesktopShell::region`].
    fn region(self, id: RegionId, view: impl IntoView) -> Self;
    /// See [`DesktopShell::overlay`].
    fn overlay(self, view: impl IntoView) -> Self;
    /// See [`DesktopShell::status`].
    fn status(self, view: impl IntoView) -> Self;
}

impl<K> DesktopShellElExt<K> for El<DesktopShell, K> {
    fn title_leading(self, view: impl IntoView) -> Self {
        self.slot(view, DesktopShell::title_leading)
    }

    fn title_center(self, view: impl IntoView) -> Self {
        self.slot(view, DesktopShell::title_center)
    }

    fn title_trailing(self, view: impl IntoView) -> Self {
        self.slot(view, DesktopShell::title_trailing)
    }

    fn primary(self, view: impl IntoView) -> Self {
        self.slot(view, DesktopShell::primary)
    }

    fn navigation(self, view: impl IntoView) -> Self {
        self.slot(view, DesktopShell::navigation)
    }

    fn navigation_footer(self, view: impl IntoView) -> Self {
        self.slot(view, DesktopShell::navigation_footer)
    }

    fn inspector(self, view: impl IntoView) -> Self {
        self.slot(view, DesktopShell::inspector)
    }

    fn bottom(self, view: impl IntoView) -> Self {
        self.slot(view, DesktopShell::bottom)
    }

    fn region(self, id: RegionId, view: impl IntoView) -> Self {
        self.slot(view, move |shell, content| shell.region(id, content))
    }

    fn overlay(self, view: impl IntoView) -> Self {
        self.slot(view, DesktopShell::overlay)
    }

    fn status(self, view: impl IntoView) -> Self {
        self.slot(view, DesktopShell::status)
    }
}

pub trait AppShellElExt<K>: Sized {
    /// The title bar; without one the shell makes its own.
    fn title_bar(self, view: impl IntoView) -> Self;
    /// The content under the title bar, filling the shell.
    fn body(self, view: impl IntoView) -> Self;
    /// The overlay layer above the body.
    fn overlay(self, view: impl IntoView) -> Self;
}

impl<K> AppShellElExt<K> for El<AppShell, K> {
    fn title_bar(self, view: impl IntoView) -> Self {
        self.slot(view, AppShell::title_bar)
    }

    fn body(self, view: impl IntoView) -> Self {
        self.slot(view, AppShell::body)
    }

    fn overlay(self, view: impl IntoView) -> Self {
        self.slot(view, AppShell::overlay)
    }
}

pub trait WorkspaceElExt<K>: Sized {
    /// The content of region `id`; the workspace places and sizes it.
    fn region(self, id: RegionId, view: impl IntoView) -> Self;
}

impl<K> WorkspaceElExt<K> for El<Workspace, K> {
    fn region(self, id: RegionId, view: impl IntoView) -> Self {
        self.slot(view, move |workspace, content| workspace.slot(id, content))
    }
}

pub trait AppTitleBarSlotsElExt<K>: Sized {
    fn leading(self, view: impl IntoView) -> Self;
    fn center(self, view: impl IntoView) -> Self;
    fn trailing(self, view: impl IntoView) -> Self;
}

impl<K> AppTitleBarSlotsElExt<K> for El<AppTitleBar, K> {
    fn leading(self, view: impl IntoView) -> Self {
        self.slot(view, AppTitleBar::leading)
    }

    fn center(self, view: impl IntoView) -> Self {
        self.slot(view, AppTitleBar::center)
    }

    fn trailing(self, view: impl IntoView) -> Self {
        self.slot(view, AppTitleBar::trailing)
    }
}
