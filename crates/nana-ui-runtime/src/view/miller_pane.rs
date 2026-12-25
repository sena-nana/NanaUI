//! Two-column [`MillerPane`] push container and [`BreakpointHysteresis`].
//!
//! In wide mode (`narrow == false`), the primary list and detail panel sit
//! side by side. Below the narrow breakpoint (`narrow == true`), opening a
//! detail view pushes the detail column across the full width while keeping the
//! primary column mounted (hidden) so scroll position and local state survive
//! navigating back.

use std::sync::{Arc, Mutex};

use nana_ui_core::{LengthSpec, MotionRole, MotionTokens, SpacingStep};

use super::controls::{StyledComponent, button, row};
use super::node::{AnyView, IntoView, ViewBuilder, widget};
use super::prop::{FieldWrite, IntoProp, PropSource};
use super::structural::when;
use crate::{AnimatableProperty, Stack};

/// Two-threshold responsive width tracker that avoids oscillation when a
/// container width jitters near a single breakpoint.
///
/// Enters narrow mode when `width <= enter_narrow_at`, and exits back to wide
/// mode only when `width >= exit_narrow_at` (`exit_narrow_at >= enter_narrow_at`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BreakpointHysteresis {
    enter_narrow_at: f32,
    exit_narrow_at: f32,
    narrow: bool,
}

impl BreakpointHysteresis {
    /// Creates a hysteresis tracker. If `exit_narrow_at < enter_narrow_at`,
    /// `exit_narrow_at` is clamped up to `enter_narrow_at`.
    pub fn new(enter_narrow_at: f32, exit_narrow_at: f32) -> Self {
        let enter = enter_narrow_at.max(f32::default());
        let exit = exit_narrow_at.max(enter);
        Self {
            enter_narrow_at: enter,
            exit_narrow_at: exit,
            narrow: false,
        }
    }

    /// Seeds the initial mode from `width` (`width <= enter_narrow_at`).
    pub fn with_initial_width(mut self, width: f32) -> Self {
        if width.is_finite() {
            self.narrow = width <= self.enter_narrow_at;
        }
        self
    }

    /// Forces the initial mode explicitly.
    pub fn with_initial_narrow(mut self, narrow: bool) -> Self {
        self.narrow = narrow;
        self
    }

    /// Updates the tracker for `width` and returns `true` when `is_narrow()`
    /// changed. Non-finite widths are ignored.
    pub fn update(&mut self, width: f32) -> bool {
        if !width.is_finite() {
            return false;
        }
        let next = if self.narrow {
            width < self.exit_narrow_at
        } else {
            width <= self.enter_narrow_at
        };
        if next != self.narrow {
            self.narrow = next;
            true
        } else {
            false
        }
    }

    /// Whether narrow single-column mode is currently active.
    pub fn is_narrow(&self) -> bool {
        self.narrow
    }

    /// Returns `(enter_narrow_at, exit_narrow_at)`.
    pub fn thresholds(&self) -> (f32, f32) {
        (self.enter_narrow_at, self.exit_narrow_at)
    }
}

/// Two-column push container ([`miller_pane`]).
pub struct MillerPane {
    primary: AnyView,
    detail: AnyView,
    narrow: PropSource<bool>,
    show_detail: PropSource<bool>,
    primary_width: Option<f32>,
    gap: Option<f32>,
    animate: bool,
    back_label: Option<PropSource<Arc<str>>>,
    on_back: Option<Arc<Mutex<dyn FnMut() + Send + 'static>>>,
}

/// Creates a two-column push [`MillerPane`] with `primary` and `detail` views.
pub fn miller_pane(primary: impl IntoView, detail: impl IntoView) -> MillerPane {
    MillerPane {
        primary: primary.into_any(),
        detail: detail.into_any(),
        narrow: false.into_source(),
        show_detail: true.into_source(),
        primary_width: None,
        gap: None,
        animate: true,
        back_label: None,
        on_back: None,
    }
}

impl MillerPane {
    /// Controls whether the container is in narrow push mode (`true`) or wide
    /// two-column mode (`false`). Defaults to `false`.
    pub fn narrow(mut self, narrow: impl IntoProp<bool>) -> Self {
        self.narrow = narrow.into_source();
        self
    }

    /// Controls whether the detail column is active/shown. Defaults to `true`.
    pub fn show_detail(mut self, show_detail: impl IntoProp<bool>) -> Self {
        self.show_detail = show_detail.into_source();
        self
    }

    /// Fixed width for the primary column in wide two-column mode when detail
    /// is visible. When unset, both columns fill available width.
    pub fn primary_width(mut self, width: f32) -> Self {
        self.primary_width = Some(width.max(f32::default()));
        self
    }

    /// Gap between primary and detail columns in wide mode. When unset, uses
    /// [`SpacingStep::Sm`].
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = Some(gap.max(f32::default()));
        self
    }

    /// Enables or disables push transition animation (defaults to `true`).
    pub fn animate(mut self, animate: bool) -> Self {
        self.animate = animate;
        self
    }

    /// Label for the built-in back button shown at the top of the detail view
    /// in narrow mode. When neither `back_label` nor `on_back` is provided,
    /// the host is expected to render its own back trigger (e.g. titlebar).
    pub fn back_label(mut self, label: impl IntoProp<Arc<str>>) -> Self {
        self.back_label = Some(label.into_source());
        self
    }

    /// Callback invoked when the built-in narrow back button is activated.
    pub fn on_back(mut self, handler: impl FnMut() + Send + 'static) -> Self {
        self.on_back = Some(Arc::new(Mutex::new(handler)));
        self
    }
}

struct MillerRowGap;

impl FieldWrite<Stack, (bool, bool, Option<f32>)> for MillerRowGap {
    const FIELD: &'static str = "MillerPane.gap";

    fn write(target: &mut Stack, (narrow, show_detail, custom_gap): (bool, bool, Option<f32>)) {
        let layout = Arc::make_mut(&mut target.node_style_mut().layout);
        if !narrow && show_detail {
            if let Some(px) = custom_gap {
                layout.gap = Some(LengthSpec::Px(px));
                layout.theme.gap = None;
            } else {
                layout.gap = Some(LengthSpec::Px(nana_ui_core::space::SM));
                layout.theme.gap = Some(crate::theme_intent::space(SpacingStep::Sm));
            }
        } else {
            layout.gap = Some(LengthSpec::Px(f32::default()));
            layout.theme.gap = None;
        }
    }

    fn differs(
        target: &Stack,
        (narrow, show_detail, custom_gap): &(bool, bool, Option<f32>),
    ) -> bool {
        let layout = &target.node_style().layout;
        let expected_gap = if !*narrow && *show_detail {
            Some(LengthSpec::Px(
                custom_gap.unwrap_or(nana_ui_core::space::SM),
            ))
        } else {
            Some(LengthSpec::Px(f32::default()))
        };
        layout.gap != expected_gap
    }
}

struct MillerPrimaryLayout;

impl FieldWrite<Stack, (bool, bool, Option<f32>)> for MillerPrimaryLayout {
    const FIELD: &'static str = "MillerPane.primary";

    fn write(target: &mut Stack, (narrow, show_detail, primary_width): (bool, bool, Option<f32>)) {
        let layout = Arc::make_mut(&mut target.node_style_mut().layout);
        if narrow && show_detail {
            layout.hidden = true;
            layout.width = Some(LengthSpec::Px(f32::default()));
            layout.flex_shrink = Some(f32::default());
        } else {
            layout.hidden = false;
            if !narrow && show_detail {
                if let Some(w) = primary_width {
                    layout.width = Some(LengthSpec::Px(w));
                    layout.flex_shrink = Some(f32::default());
                } else {
                    layout.width = Some(LengthSpec::Fill);
                    layout.flex_shrink = None;
                }
            } else {
                layout.width = Some(LengthSpec::Fill);
                layout.flex_shrink = None;
            }
        }
    }

    fn differs(
        target: &Stack,
        (narrow, show_detail, primary_width): &(bool, bool, Option<f32>),
    ) -> bool {
        let layout = &target.node_style().layout;
        let expected_hidden = *narrow && *show_detail;
        let expected_width = if expected_hidden {
            Some(LengthSpec::Px(f32::default()))
        } else if !*narrow && *show_detail {
            Some(primary_width.map_or(LengthSpec::Fill, LengthSpec::Px))
        } else {
            Some(LengthSpec::Fill)
        };
        layout.hidden != expected_hidden || layout.width != expected_width
    }
}

struct MillerDetailLayout;

impl FieldWrite<Stack, bool> for MillerDetailLayout {
    const FIELD: &'static str = "MillerPane.detail";

    fn write(target: &mut Stack, show_detail: bool) {
        let layout = Arc::make_mut(&mut target.node_style_mut().layout);
        if show_detail {
            layout.hidden = false;
            layout.width = Some(LengthSpec::Fill);
            layout.opacity = None;
        } else {
            layout.hidden = true;
            layout.width = Some(LengthSpec::Px(f32::default()));
            layout.opacity = Some(f32::default());
        }
    }

    fn differs(target: &Stack, show_detail: &bool) -> bool {
        let layout = &target.node_style().layout;
        let expected_hidden = !*show_detail;
        let expected_opacity = if *show_detail {
            None
        } else {
            Some(f32::default())
        };
        layout.hidden != expected_hidden || layout.opacity != expected_opacity
    }
}

fn share_prop<T: Clone + Send + Sync + 'static>(
    source: PropSource<T>,
) -> Arc<dyn Fn() -> T + Send + Sync + 'static> {
    match source {
        PropSource::Const(v) => Arc::new(move || v.clone()),
        PropSource::Signal(s) => Arc::new(move || s.get()),
        PropSource::Computed(c) => Arc::new(move || c.get()),
        PropSource::Dyn(f) => {
            let shared = Mutex::new(f);
            Arc::new(move || (shared.lock().unwrap())())
        }
    }
}

impl IntoView for MillerPane {
    fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
        let narrow = share_prop(self.narrow);
        let show_detail = share_prop(self.show_detail);
        let primary_width = self.primary_width;
        let custom_gap = self.gap;
        let back_label = self.back_label.map(share_prop);
        let on_back = self.on_back;

        let narrow_primary = Arc::clone(&narrow);
        let detail_primary = Arc::clone(&show_detail);
        let primary_el = widget(Stack::column(f32::default()).height(LengthSpec::Fill))
            .prop::<(bool, bool, Option<f32>), MillerPrimaryLayout>(move || {
                (narrow_primary(), detail_primary(), primary_width)
            })
            .children(self.primary);

        let mut detail_children: Vec<AnyView> = Vec::new();
        if back_label.is_some() || on_back.is_some() {
            let label = back_label.unwrap_or_else(|| Arc::new(|| Arc::<str>::from("←")));
            let narrow_back = Arc::clone(&narrow);
            let detail_back = Arc::clone(&show_detail);
            let back_row = when(
                move || narrow_back() && detail_back(),
                move || {
                    let label = Arc::clone(&label);
                    let mut btn = button(move || label().to_string());
                    if let Some(handler) = on_back.clone() {
                        btn = btn.on_activate(move || {
                            if let Ok(mut guard) = handler.lock() {
                                guard();
                            }
                        });
                    }
                    row().width(LengthSpec::Fill).children(btn)
                },
            );
            detail_children.push(back_row.into_any());
        }
        detail_children.push(self.detail);

        let detail_panel = Arc::clone(&show_detail);
        let mut detail_el = widget(Stack::column(f32::default()).height(LengthSpec::Fill))
            .prop::<bool, MillerDetailLayout>(move || detail_panel())
            .children(detail_children);
        if self.animate {
            let duration = MotionTokens::DEFAULT.duration(MotionRole::SidebarCollapse);
            detail_el =
                detail_el.animate([super::Implicit::new(AnimatableProperty::Opacity, duration)]);
        }

        widget(
            Stack::row(f32::default())
                .width(LengthSpec::Fill)
                .height(LengthSpec::Fill),
        )
        .prop::<(bool, bool, Option<f32>), MillerRowGap>(move || {
            (narrow(), show_detail(), custom_gap)
        })
        .children((primary_el, detail_el))
        .build(vb);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{column, signal, text};
    use crate::{AppContext, DocumentId};

    #[test]
    fn breakpoint_hysteresis_avoids_boundary_jitter() {
        let mut h = BreakpointHysteresis::new(400.0, 440.0).with_initial_width(480.0);
        assert!(!h.is_narrow());
        // Dropping to 420 stays wide because enter threshold is 400.
        assert!(!h.update(420.0));
        assert!(!h.is_narrow());
        // Dropping to 400 enters narrow mode.
        assert!(h.update(400.0));
        assert!(h.is_narrow());
        // Growing to 430 stays narrow because exit threshold is 440.
        assert!(!h.update(430.0));
        assert!(h.is_narrow());
        // Reaching 440 exits back to wide mode.
        assert!(h.update(440.0));
        assert!(!h.is_narrow());
        // Non-finite values are ignored.
        assert!(!h.update(f32::NAN));
        assert!(!h.is_narrow());
    }

    #[test]
    fn miller_pane_switches_between_two_column_and_narrow_push_without_unmounting_primary() {
        let mut cx = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        let parent = cx
            .create_component(doc, Stack::column(0.0))
            .unwrap()
            .stable_id();
        let narrow = signal(false);
        let show_detail = signal(true);
        let backed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let backed_clone = Arc::clone(&backed);

        cx.mount_view(parent, move || {
            miller_pane(
                column().children(text("主列")),
                column().children(text("详情列")),
            )
            .narrow(narrow)
            .show_detail(show_detail)
            .primary_width(128.0)
            .back_label("返回")
            .on_back(move || {
                backed_clone.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                show_detail.set(false);
            })
        })
        .unwrap();
        cx.flush_reactive().unwrap();

        let container = cx.world().node(parent).unwrap().children[0];
        let cols = &cx.world().node(container).unwrap().children;
        let primary_id = cols[0];
        let detail_id = cols[1];

        // Wide mode with detail: both visible, primary fixed 128px.
        let p_style = cx.world().node_style(primary_id).unwrap();
        assert!(!p_style.layout.hidden);
        assert_eq!(p_style.layout.width, Some(LengthSpec::Px(128.0)));
        assert!(!cx.world().node_style(detail_id).unwrap().layout.hidden);

        // Narrow mode with detail: primary hidden (keeps node id!), detail visible full width.
        narrow.set(true);
        cx.flush_reactive().unwrap();
        assert!(cx.world().node_style(primary_id).unwrap().layout.hidden);
        assert!(!cx.world().node_style(detail_id).unwrap().layout.hidden);

        // Narrow mode with detail closed: primary visible full width, detail hidden.
        show_detail.set(false);
        cx.flush_reactive().unwrap();
        let p_style = cx.world().node_style(primary_id).unwrap();
        assert!(!p_style.layout.hidden);
        assert_eq!(p_style.layout.width, Some(LengthSpec::Fill));
        assert!(cx.world().node_style(detail_id).unwrap().layout.hidden);
    }
}
