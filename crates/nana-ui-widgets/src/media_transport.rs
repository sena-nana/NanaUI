//! Media transport chrome with host-owned scene extras.
//!
//! Built-in controls are play, progress (seek or live meter), volume, settings
//! and fullscreen. Applications append scene-specific widgets into named slots.
//! An empty or fully hidden `secondary` slot collapses the bar to a single row.
//!
//! [`MediaTransportDensity`] picks the regular two-level chrome, a compact
//! single row, a stacked variant with the progress on its own line, or the
//! mini player's thin progress rail over one row of controls; [`MediaTransportPlacement`] floats the bar over its stage or
//! lets it take part in the parent's layout (a shell mini player strip, the
//! bottom bar of a second window). Both are plain fields: the next
//! [`AppContext::sync_media_transport_bar`] applies a change to assembled
//! chrome.
//!
//! Seeking commits on release: dragging the progress range only previews the
//! time readout, and [`MediaTransportEvent::Seek`] fires once per committed
//! value (each keyboard step commits, as a native range does). A drag is
//! bracketed by [`MediaTransportEvent::SeekStarted`] and
//! [`MediaTransportEvent::SeekEnded`], so a host can hold its position
//! updates while the user drags. Volume follows the drag live.
//!
//! The settings menu's items are the application's
//! ([`MediaTransportBar::settings_content`], a view's `.settings(..)`).
//!
//! Idle hide is [`nana_ui_runtime::OverlayVisibility`] held on this control and driven by
//! [`nana_ui_runtime::AppContext::sync_overlay_visibility`], or by the runtime itself
//! when [`MediaTransportBar::auto_hide`] is on; an inline bar that nothing
//! drives stays visible. It is kept apart from the bar's own
//! `hidden` (a view's `.visible(..)`), which stays the application's: the bar
//! shows while neither hides it ([`MediaTransportBar::shown`]), so hiding it
//! while playback is unavailable and the idle hide do not undo each other.

use std::sync::Arc;

use nana_ui_core::{
    AlignSpec, ControlSize, FlexDirection, FlexWrap, Icon, JustifySpec, LayoutStyle, LengthSpec,
    PointerEventsSpec, PopoverPlacement, PositionSpec, SemanticColorRole, space,
};
use nana_ui_runtime::Icons;

use crate::{RangeField, RangeMarker};
use nana_ui_runtime::__framework::PROGRESS_GIRTH;
use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, ActionMenu, AppContext, ComponentView, Divider, Entity,
    FrameworkError, InteractionState, MutationQueue, NodeKind, NodeStyle, OverlayVisibility,
    Popover, Progress, StableNodeId, UiWorld,
};
use nana_ui_runtime::{Activate, IconButton, Stack, Text};
use nana_ui_runtime::{RangeChanged, RangeDragging, RangeInput};

const BAR_MAX_WIDTH: f32 = 820.0;
const BAR_MARGIN: f32 = space::XL;
const BAR_Z_INDEX: i32 = 30;
const BACKPLATE_OPACITY: f32 = 0.88;
const VOLUME_POPOVER_WIDTH: f32 = nana_ui_runtime::__framework::popover::POPOVER_WIDTH;
/// [`MediaTransportDensity::Mini`]: the progress rail's drawn girth, the
/// transparent band around it that takes the pointer, and the inline volume
/// rail.
const MINI_PROGRESS_GIRTH: f32 = space::XXS;
const MINI_PROGRESS_HIT: f32 = space::XXXL;
const MINI_VOLUME_GIRTH: f32 = space::XS;

/// Built-in transport action. Scene extras keep their own events.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MediaTransportEvent {
    PlayPause,
    /// A committed seek target in seconds: pointer release or a keyboard /
    /// accessibility step, never an in-flight drag.
    Seek(f64),
    /// The user began dragging the progress; the readout previews the drag.
    SeekStarted,
    /// The drag ended: after its `Seek` when it moved the position, or
    /// without one when it was cancelled or let go where it began.
    SeekEnded,
    /// Live volume in `0..=100`, including drag previews.
    Volume(f64),
    Fullscreen,
    /// The mute button of [`MediaTransportDensity::Mini`]: the muted state
    /// the user asked for, the opposite of the bar's `muted`.
    Mute(bool),
    /// The bar's settings menu or volume popover opened. An open menu holds
    /// the bar visible: sync the overlay
    /// ([`AppContext::sync_overlay_visibility`]) so the hold starts now.
    MenuOpened,
    /// That menu closed, however it closed (its trigger, Escape, a press
    /// elsewhere, the menu hidden). Sync the overlay again: the idle timer
    /// restarts from here, where nothing else would wake the host.
    MenuClosed,
}

/// How much chrome the bar spends on its controls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MediaTransportDensity {
    /// Controls row with the time readout above the progress range; the
    /// `secondary` slot opens a second row.
    #[default]
    Regular,
    /// One tight row with the readout beside the range. Settings and
    /// fullscreen are hidden unless shown explicitly; every slot still works.
    Compact,
    /// Compact controls with current time, range, and total duration on a
    /// full-width line above them, so a narrow surface keeps a usable seek track
    /// instead of squeezing it between the buttons.
    Stacked,
    /// A mini player's chrome. The progress is a 2px rail along the bar's
    /// top edge inside a 16px transparent pointer band centred on it, which
    /// reaches over the content above the bar; a live stream shows its meter
    /// there instead. One row below holds play, a mute
    /// button ([`MediaTransportEvent::Mute`]), a volume rail without a thumb,
    /// the leading slot, then the time readout and the trailing slot. There
    /// is no volume popover; settings and fullscreen are hidden unless shown
    /// explicitly. Usually inline: [`MediaTransportBar::mini`].
    Mini,
}

/// Where the bar sits relative to its parent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MediaTransportPlacement {
    /// Absolute along the parent's bottom edge, capped at `max_width`; only
    /// the chrome takes hits, so the stage underneath stays interactive.
    #[default]
    Overlay,
    /// In the parent's flow with the chrome's own height, filling the width
    /// the parent gives it. `max_width` does not apply.
    Inline,
}

/// Icons the host supplies for chrome that is not in the shell catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaTransportIcons {
    pub play: Icon,
    pub pause: Icon,
    pub volume: Icon,
    pub volume_muted: Icon,
    pub fullscreen: Icon,
    pub fullscreen_exit: Icon,
    pub settings: Icon,
}

impl Default for MediaTransportIcons {
    fn default() -> Self {
        Self {
            play: Icons::MonitorPlay,
            pause: Icons::Minimize,
            volume: Icons::Eye,
            volume_muted: Icons::Eye,
            fullscreen: Icons::Maximize,
            fullscreen_exit: Icons::Restore,
            settings: Icons::Settings,
        }
    }
}

/// Application nodes the bar places in its groups: [`MediaTransportBar::leading_content`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct MediaTransportContent {
    leading: Option<StableNodeId>,
    trailing: Option<StableNodeId>,
    secondary: Option<StableNodeId>,
    settings: Option<StableNodeId>,
}

/// Child nodes [`AppContext::assemble_media_transport_bar`] owns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaTransportSlots {
    pub chrome: Option<StableNodeId>,
    pub row: Option<StableNodeId>,
    pub center: Option<StableNodeId>,
    pub play: Option<StableNodeId>,
    pub leading: Option<StableNodeId>,
    pub time: Option<StableNodeId>,
    /// The total-duration endpoint readout used by [`MediaTransportDensity::Stacked`].
    /// In other densities this node stays hidden and [`Self::time`] keeps the
    /// historical combined readout.
    pub time_duration: Option<StableNodeId>,
    pub seek: Option<StableNodeId>,
    pub live_progress: Option<StableNodeId>,
    pub trailing: Option<StableNodeId>,
    pub volume: Option<StableNodeId>,
    pub volume_menu: Option<StableNodeId>,
    /// Holds [`Self::volume_menu`] so the popover can be hidden as a whole.
    pub volume_group: Option<StableNodeId>,
    /// [`MediaTransportDensity::Mini`]'s mute button; hidden otherwise.
    pub mute: Option<StableNodeId>,
    /// [`MediaTransportDensity::Mini`]'s progress line above the controls,
    /// holding the seek range or the live meter; hidden otherwise.
    pub strip: Option<StableNodeId>,
    /// Holds [`Self::settings`] so the menu can be hidden as a whole.
    pub settings_group: Option<StableNodeId>,
    pub settings: Option<StableNodeId>,
    pub fullscreen: Option<StableNodeId>,
    pub secondary: Option<StableNodeId>,
    pub secondary_row: Option<StableNodeId>,
}

/// Media transport bar (`nana.media-transport-bar`).
#[derive(Debug, Clone, PartialEq)]
pub struct MediaTransportBar {
    pub playing: bool,
    pub live: bool,
    pub fullscreen: bool,
    pub muted: bool,
    pub disabled: bool,
    /// Whether the on-demand media can be sought right now (it may still be
    /// loading or have no known duration). When false the range stays in
    /// place, disabled; live media shows its meter regardless.
    pub seekable: bool,
    /// The playback position in seconds. Ignored while [`Self::source`] is
    /// set: the bar then shows the source's resource time.
    pub position: f64,
    /// The media's duration in seconds, always the application's.
    pub duration: f64,
    /// A time-sampled resource node ([`crate::Video`] or
    /// [`nana_ui_runtime::GpuTextureView`] with a [`nana_ui_runtime::MediaTimeMapping`]) the bar
    /// reads its position from (Issue #303). The progress and the picture are
    /// then the same moment, and the bar keeps no playhead of its own: a drag
    /// previews only the readout, and the committed
    /// [`MediaTransportEvent::Seek`] is the application's to write into the
    /// mapping (see [`nana_ui_runtime::MediaTimeMapping::seeked`]) or the document's
    /// presentation time.
    pub source: Option<StableNodeId>,
    /// Marks copied onto the seek range. The volume range never receives them.
    pub markers: Arc<[RangeMarker]>,
    pub volume: f64,
    pub max_width: f32,
    pub density: MediaTransportDensity,
    pub placement: MediaTransportPlacement,
    /// `None` shows the play button in every density; `Some(false)` hides
    /// it (a live room that is not ready to play).
    pub show_play: Option<bool>,
    /// `None` follows the density: shown when regular, hidden when compact.
    pub show_settings: Option<bool>,
    /// `None` follows the density: shown when regular, hidden when compact.
    pub show_fullscreen: Option<bool>,
    /// The runtime drives the idle hide itself; see [`Self::auto_hide`].
    pub auto_hide: bool,
    pub icons: MediaTransportIcons,
    /// The controls' accessible names; `None` says the framework's
    /// (`media.play`, `media.pause`, `media.volume`, `media.mute`,
    /// `media.unmute`, `media.settings`, `media.fullscreen`,
    /// `media.exit_fullscreen`).
    pub play_label: Option<Arc<str>>,
    pub pause_label: Option<Arc<str>>,
    pub volume_label: Option<Arc<str>>,
    pub mute_label: Option<Arc<str>>,
    pub unmute_label: Option<Arc<str>>,
    pub settings_label: Option<Arc<str>>,
    pub fullscreen_label: Option<Arc<str>>,
    pub fullscreen_exit_label: Option<Arc<str>>,
    pub style: NodeStyle,
    pub(crate) slots: MediaTransportSlots,
    pub(crate) content: MediaTransportContent,
    pub(crate) visibility: OverlayVisibility,
    pub(crate) menu_was_open: bool,
    /// One of the bar's own menus opened or closed since its runtime-driven
    /// policy last ran.
    pub(crate) menu_toggled: bool,
    /// Chrome layout the assembled children carry, so a playback tick skips
    /// the layout pass.
    pub(crate) applied: Option<ChromeLayout>,
}

/// The bar's accessible names: its own, else the framework's.
struct MediaLabels {
    play: Arc<str>,
    pause: Arc<str>,
    volume: Arc<str>,
    mute: Arc<str>,
    unmute: Arc<str>,
    settings: Arc<str>,
    fullscreen: Arc<str>,
    fullscreen_exit: Arc<str>,
    progress: Arc<str>,
}

impl MediaTransportBar {
    fn labels(&self, strings: &nana_ui_core::FrameworkStrings) -> MediaLabels {
        let label = |own: &Option<Arc<str>>, framework: &Arc<str>| {
            Arc::clone(own.as_ref().unwrap_or(framework))
        };
        MediaLabels {
            play: label(&self.play_label, &strings.media_play),
            pause: label(&self.pause_label, &strings.media_pause),
            volume: label(&self.volume_label, &strings.media_volume),
            mute: label(&self.mute_label, &strings.media_mute),
            unmute: label(&self.unmute_label, &strings.media_unmute),
            settings: label(&self.settings_label, &strings.media_settings),
            fullscreen: label(&self.fullscreen_label, &strings.media_fullscreen),
            fullscreen_exit: label(&self.fullscreen_exit_label, &strings.media_exit_fullscreen),
            progress: Arc::clone(&strings.media_progress),
        }
    }

    pub fn new() -> Self {
        Self {
            playing: false,
            live: false,
            fullscreen: false,
            muted: false,
            disabled: false,
            seekable: true,
            position: 0.0,
            duration: 0.0,
            source: None,
            markers: Arc::from([]),
            volume: 100.0,
            max_width: BAR_MAX_WIDTH,
            density: MediaTransportDensity::Regular,
            placement: MediaTransportPlacement::Overlay,
            show_play: None,
            show_settings: None,
            show_fullscreen: None,
            auto_hide: false,
            icons: MediaTransportIcons::default(),
            play_label: None,
            pause_label: None,
            volume_label: None,
            mute_label: None,
            unmute_label: None,
            settings_label: None,
            fullscreen_label: None,
            fullscreen_exit_label: None,
            style: bar_style(),
            slots: MediaTransportSlots::default(),
            content: MediaTransportContent::default(),
            visibility: OverlayVisibility::default(),
            menu_was_open: false,
            menu_toggled: false,
            applied: None,
        }
    }

    pub fn live(mut self, live: bool) -> Self {
        self.live = live;
        self
    }

    /// Read the position from a time-sampled resource node; see
    /// [`Self::source`].
    pub fn source(mut self, node: Option<StableNodeId>) -> Self {
        self.source = node;
        self
    }

    /// An application node the bar keeps in its leading group, after play.
    /// Hosts that build the bar themselves append to [`Self::leading`]
    /// instead; views use `El::leading`.
    pub fn leading_content(mut self, node: StableNodeId) -> Self {
        self.content.leading = Some(node);
        self
    }

    /// An application node the bar keeps in its trailing group.
    pub fn trailing_content(mut self, node: StableNodeId) -> Self {
        self.content.trailing = Some(node);
        self
    }

    /// An application node the bar keeps in its second row.
    pub fn secondary_content(mut self, node: StableNodeId) -> Self {
        self.content.secondary = Some(node);
        self
    }

    /// An application node the bar keeps in its settings menu: the items
    /// (theatre, a window of its own, stop) the menu shows when opened.
    pub fn settings_content(mut self, node: StableNodeId) -> Self {
        self.content.settings = Some(node);
        self
    }

    pub fn seekable(mut self, seekable: bool) -> Self {
        self.seekable = seekable;
        self
    }

    pub fn icons(mut self, icons: MediaTransportIcons) -> Self {
        self.icons = icons;
        self
    }

    pub fn max_width(mut self, max_width: f32) -> Self {
        self.max_width = max_width.max(0.0);
        self
    }

    pub fn density(mut self, density: MediaTransportDensity) -> Self {
        self.density = density;
        self
    }

    pub fn placement(mut self, placement: MediaTransportPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// Configure the compact transport used by an in-flow mini player.
    pub fn compact_inline(mut self) -> Self {
        self.density = MediaTransportDensity::Compact;
        self.placement = MediaTransportPlacement::Inline;
        self
    }

    /// Configure the compact transport used by a detached player window.
    pub fn compact_overlay(mut self) -> Self {
        self.density = MediaTransportDensity::Compact;
        self.placement = MediaTransportPlacement::Overlay;
        self
    }

    /// Configure the in-flow mini player: [`MediaTransportDensity::Mini`]
    /// with [`MediaTransportPlacement::Inline`].
    pub fn mini(mut self) -> Self {
        self.density = MediaTransportDensity::Mini;
        self.placement = MediaTransportPlacement::Inline;
        self
    }

    /// Show or hide the play button; hidden, it takes no focus or press.
    pub fn show_play(mut self, show: bool) -> Self {
        self.show_play = Some(show);
        self
    }

    pub fn show_settings(mut self, show: bool) -> Self {
        self.show_settings = Some(show);
        self
    }

    pub fn show_fullscreen(mut self, show: bool) -> Self {
        self.show_fullscreen = Some(show);
        self
    }

    /// Let the runtime run the idle hide from the input it routes and its own
    /// clock, with no host calls. Its parent defines the picture's stage.
    ///
    /// While `playing` and not `disabled`, the bar hides
    /// [`nana_ui_runtime::OVERLAY_IDLE`] after the last activity: a pointer moving,
    /// pressing or releasing over the bar's parent (its stage), or any key
    /// press in the document. The pointer leaving the stage or window hides
    /// it at once, paused or not, until stage activity or a key press. An open
    /// menu, a drag (seeking, volume) and keyboard focus inside the bar hold it; a
    /// control focused by a click does not. When a hold ends outside the
    /// stage, the bar hides immediately. Each flip emits
    /// [`nana_ui_runtime::OverlayVisibilityChanged`], so a title bar over the same
    /// picture can follow it. Do not also drive this bar through
    /// [`AppContext::sync_overlay_visibility`] or
    /// [`AppContext::reveal_overlay`]: those take the host's clock.
    pub fn auto_hide(mut self, enabled: bool) -> Self {
        self.auto_hide = enabled;
        self
    }

    pub fn slots(&self) -> &MediaTransportSlots {
        &self.slots
    }

    /// Whether the bar shows: the application has not hidden it (its style's
    /// `hidden`, a view's `.visible(..)`) and the idle policy has not either.
    pub fn shown(&self) -> bool {
        !self.style.layout.hidden && self.visibility.visible()
    }

    pub fn leading(&self) -> Option<Entity<Stack>> {
        self.slots.leading.map(Entity::from_stable_id)
    }

    pub fn trailing(&self) -> Option<Entity<Stack>> {
        self.slots.trailing.map(Entity::from_stable_id)
    }

    pub fn secondary(&self) -> Option<Entity<Stack>> {
        self.slots.secondary.map(Entity::from_stable_id)
    }

    pub fn settings(&self) -> Option<Entity<ActionMenu>> {
        self.slots.settings.map(Entity::from_stable_id)
    }

    pub fn play(&self) -> Option<Entity<IconButton>> {
        self.slots.play.map(Entity::from_stable_id)
    }

    pub fn time(&self) -> Option<Entity<Text>> {
        self.slots.time.map(Entity::from_stable_id)
    }

    pub fn time_duration(&self) -> Option<Entity<Text>> {
        self.slots.time_duration.map(Entity::from_stable_id)
    }

    pub fn seek(&self) -> Option<Entity<RangeField>> {
        self.slots.seek.map(Entity::from_stable_id)
    }

    pub fn live_progress(&self) -> Option<Entity<Progress>> {
        self.slots.live_progress.map(Entity::from_stable_id)
    }

    pub fn volume(&self) -> Option<Entity<RangeField>> {
        self.slots.volume.map(Entity::from_stable_id)
    }

    pub fn volume_menu(&self) -> Option<Entity<Popover>> {
        self.slots.volume_menu.map(Entity::from_stable_id)
    }

    pub fn fullscreen_button(&self) -> Option<Entity<IconButton>> {
        self.slots.fullscreen.map(Entity::from_stable_id)
    }

    pub fn mute_button(&self) -> Option<Entity<IconButton>> {
        self.slots.mute.map(Entity::from_stable_id)
    }

    fn chrome_layout(&self) -> ChromeLayout {
        let regular = self.density == MediaTransportDensity::Regular;
        ChromeLayout {
            density: self.density,
            max_width: match self.placement {
                MediaTransportPlacement::Overlay => Some(self.max_width.to_bits()),
                MediaTransportPlacement::Inline => None,
            },
            play: self.show_play.unwrap_or(true),
            settings: self.show_settings.unwrap_or(regular),
            fullscreen: self.show_fullscreen.unwrap_or(regular),
        }
    }
}

impl Default for MediaTransportBar {
    fn default() -> Self {
        Self::new()
    }
}

/// Layout of the assembled chrome that depends on bar configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChromeLayout {
    density: MediaTransportDensity,
    /// `f32` bits; `None` when the placement does not cap the width.
    max_width: Option<u32>,
    play: bool,
    settings: bool,
    fullscreen: bool,
}

impl ChromeLayout {
    fn mini(self) -> bool {
        self.density == MediaTransportDensity::Mini
    }

    fn chrome(self, layout: &mut LayoutStyle) {
        layout.max_width = self
            .max_width
            .map(|bits| LengthSpec::Px(f32::from_bits(bits)));
        // The mini rail sits right on the controls row.
        layout.gap = Some(LengthSpec::Px(if self.mini() { 0.0 } else { space::MD }));
        layout.theme.gap = (!self.mini()).then(|| {
            nana_ui_runtime::__framework::theme_intent::space(nana_ui_core::SpacingStep::Md)
        });
    }

    fn row(self, layout: &mut LayoutStyle) {
        let (gap, inline, top, bottom) = match self.density {
            MediaTransportDensity::Regular => (space::XL, space::XL, space::XL, space::XS),
            MediaTransportDensity::Compact | MediaTransportDensity::Stacked => {
                (space::MD, space::MD, space::SM, space::SM)
            }
            MediaTransportDensity::Mini => (space::MD, space::MD, space::XS, space::XS),
        };
        // Stacked: the center takes the first line (see `center`); the button
        // groups wrap onto the second, pushed to its two ends. Mini hides the
        // center that otherwise takes the free width, so its two groups are
        // pushed apart the same way.
        let stacked = self.density == MediaTransportDensity::Stacked;
        layout.flex_wrap = if stacked {
            FlexWrap::Wrap
        } else {
            FlexWrap::NoWrap
        };
        layout.justify_content = if stacked || self.mini() {
            JustifySpec::SpaceBetween
        } else {
            JustifySpec::Start
        };
        layout.row_gap = stacked.then_some(LengthSpec::Px(space::XS));
        layout.gap = Some(LengthSpec::Px(gap));
        layout.padding_left = Some(LengthSpec::Px(inline));
        layout.padding_right = Some(LengthSpec::Px(inline));
        layout.padding_top = Some(LengthSpec::Px(top));
        layout.padding_bottom = Some(LengthSpec::Px(bottom));
        use nana_ui_core::SpacingStep;
        let (gap_step, inline_step, top_step, bottom_step) = match self.density {
            MediaTransportDensity::Regular => (
                SpacingStep::Xl,
                SpacingStep::Xl,
                SpacingStep::Xl,
                SpacingStep::Xs,
            ),
            MediaTransportDensity::Compact | MediaTransportDensity::Stacked => (
                SpacingStep::Md,
                SpacingStep::Md,
                SpacingStep::Sm,
                SpacingStep::Sm,
            ),
            MediaTransportDensity::Mini => (
                SpacingStep::Md,
                SpacingStep::Md,
                SpacingStep::Xs,
                SpacingStep::Xs,
            ),
        };
        layout.theme.row_gap =
            stacked.then(|| nana_ui_runtime::__framework::theme_intent::space(SpacingStep::Xs));
        layout.theme.gap = Some(nana_ui_runtime::__framework::theme_intent::space(gap_step));
        layout.theme.padding_left = Some(nana_ui_runtime::__framework::theme_intent::space(
            inline_step,
        ));
        layout.theme.padding_right = Some(nana_ui_runtime::__framework::theme_intent::space(
            inline_step,
        ));
        layout.theme.padding_top =
            Some(nana_ui_runtime::__framework::theme_intent::space(top_step));
        layout.theme.padding_bottom = Some(nana_ui_runtime::__framework::theme_intent::space(
            bottom_step,
        ));
    }

    fn center(self, layout: &mut LayoutStyle) {
        let (direction, gap, align) = match self.density {
            MediaTransportDensity::Regular => {
                (FlexDirection::Column, space::XXS, AlignSpec::Stretch)
            }
            MediaTransportDensity::Compact
            | MediaTransportDensity::Stacked
            | MediaTransportDensity::Mini => (FlexDirection::Row, space::MD, AlignSpec::Center),
        };
        // Mini moves the progress onto its rail and the time beside the
        // trailing slot; nothing is left to show here.
        layout.hidden = self.mini();
        let stacked = self.density == MediaTransportDensity::Stacked;
        layout.order = if stacked { -1 } else { 0 };
        layout.flex_basis = stacked.then_some(LengthSpec::Percent(100.0));
        layout.direction = Some(direction);
        layout.gap = Some(LengthSpec::Px(gap));
        layout.align_items = align;
        layout.theme.gap = Some(nana_ui_runtime::__framework::theme_intent::space(
            if self.density == MediaTransportDensity::Regular {
                nana_ui_core::SpacingStep::Xxs
            } else {
                nana_ui_core::SpacingStep::Md
            },
        ));
    }
}

/// Placement-independent defaults; [`MediaTransportBar::project`] adds the
/// placement.
fn bar_style() -> NodeStyle {
    let mut style = NodeStyle::default();
    let layout = Arc::make_mut(&mut style.layout);
    layout.min_width = Some(LengthSpec::Px(0.0));
    layout.direction = Some(FlexDirection::Row);
    layout.width = Some(LengthSpec::Fill);
    style
}

pub(crate) static MEDIA_AUTO_OVERLAY_OPS: nana_ui_runtime::__framework::hooks::AutoOverlayOps =
    nana_ui_runtime::__framework::hooks::AutoOverlayOps {
        has_active: MediaTransportBar::has_auto_overlays,
        deadline: MediaTransportBar::auto_overlay_deadline,
        route: MediaTransportBar::route_auto_overlays,
    };

pub fn install_media_transport_capabilities(
    caps: &mut nana_ui_runtime::__framework::hooks::CapabilityRegistry,
) {
    caps.set(nana_ui_runtime::__framework::hooks::AutoOverlayDriver(
        |cx, id, reveal| {
            MediaTransportBar::drive_auto_overlay(cx, Entity::from_stable_id(id), reveal)
        },
    ));
    caps.set_auto_overlay_ops(&MEDIA_AUTO_OVERLAY_OPS);
    caps.add_frame_ticker(|cx, _| MediaTransportBar::drive_due_auto_overlays(cx));
    caps.add_frame_ticker(|cx, _| MediaTransportBar::sync_media_bound_bars(cx));
}

impl ComponentView for MediaTransportBar {
    const TYPE_ID: Option<&'static str> =
        Some(crate::component_descriptors::MEDIA_TRANSPORT_BAR.type_id);

    const BEHAVIOR: nana_ui_runtime::scene_contract::TypeBehavior<Self> =
        nana_ui_runtime::scene_contract::TypeBehavior {
            capabilities: Some(install_media_transport_capabilities),
            assembler: Some(MediaTransportBar::assemble),
            control: Some(&crate::view::controls::control_fields::MediaTransportBar),
            ..nana_ui_runtime::scene_contract::TypeBehavior::NONE
        };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "media-transport-bar".into(),
        }
    }

    fn reconcile(&mut self, mut next: Self) {
        next.slots = self.slots.clone();
        next.visibility = self.visibility.clone();
        next.menu_was_open = self.menu_was_open;
        next.menu_toggled = self.menu_toggled;
        next.applied = self.applied;
        *self = next;
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let mut style = self.style.clone();
        let layout = Arc::make_mut(&mut style.layout);
        // Hidden by the application or by the idle policy: two owners, one
        // box, so neither write undoes the other.
        layout.hidden = !self.shown();
        layout.pointer_events = Some(PointerEventsSpec::None);
        layout.justify_content = JustifySpec::Center;
        layout.width = Some(LengthSpec::Fill);
        match self.placement {
            MediaTransportPlacement::Overlay => {
                for (unset, property) in [
                    (
                        layout.offset_bottom.is_none(),
                        nana_ui_core::ThemeProperty::OffsetBottom,
                    ),
                    (
                        layout.padding_left.is_none(),
                        nana_ui_core::ThemeProperty::PaddingLeft,
                    ),
                    (
                        layout.padding_right.is_none(),
                        nana_ui_core::ThemeProperty::PaddingRight,
                    ),
                ] {
                    if unset {
                        layout.theme.set(
                            property,
                            Some(nana_ui_runtime::__framework::theme_intent::space(
                                nana_ui_core::SpacingStep::Xl,
                            )),
                        );
                    }
                }
                layout.position = PositionSpec::Absolute;
                layout.offset_left.get_or_insert(LengthSpec::Px(0.0));
                layout.offset_right.get_or_insert(LengthSpec::Px(0.0));
                layout
                    .offset_bottom
                    .get_or_insert(LengthSpec::Px(BAR_MARGIN));
                layout.z_index.get_or_insert(BAR_Z_INDEX);
                layout
                    .padding_left
                    .get_or_insert(LengthSpec::Px(BAR_MARGIN));
                layout
                    .padding_right
                    .get_or_insert(LengthSpec::Px(BAR_MARGIN));
                layout.align_items = AlignSpec::End;
            }
            MediaTransportPlacement::Inline => {
                layout.align_items = AlignSpec::Center;
            }
        }
        project_common(
            id,
            world,
            mutations,
            &style,
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            AccessibilityState {
                role: AccessibilityRole::Toolbar,
                label: Some(Arc::clone(&world.framework_strings().media_controls)),
                ..AccessibilityState::default()
            },
        );
    }
}

impl MediaTransportBar {
    /// Builds the chrome, slot stacks and built-in controls. Idempotent.
    pub fn assemble(
        cx: &mut AppContext,
        bar: Entity<MediaTransportBar>,
    ) -> Result<bool, FrameworkError> {
        let document = cx
            .world()
            .node(bar.stable_id())
            .ok_or(FrameworkError::MissingView(bar.stable_id()))?
            .document;
        let created = cx.read(bar, |bar| bar.slots.play.is_none())?;
        if created {
            let snapshot = cx.read(bar, Clone::clone)?;
            let labels = snapshot.labels(cx.world().framework_strings());
            let chrome = cx.create_detached_component(
                document,
                Stack::column(space::MD)
                    .gap_theme(nana_ui_core::SpacingStep::Md)
                    .hittable()
                    .radius(nana_ui_core::RadiusTier::Md)
                    .with_layout(|layout| {
                        layout.position = PositionSpec::Relative;
                        layout.width = Some(LengthSpec::Fill);
                        layout.min_width = Some(LengthSpec::Px(0.0));
                        layout.flex_grow = Some(1.0);
                        layout.flex_shrink = Some(1.0);
                        layout.pointer_events = Some(PointerEventsSpec::Auto);
                    }),
            )?;
            cx.append_child(bar, chrome)?;
            let backplate = cx.create_detached_component(
                document,
                Stack::column(0.0)
                    .surface(SemanticColorRole::Surface)
                    .radius(nana_ui_core::RadiusTier::Md)
                    .with_layout(|layout| {
                        layout.position = PositionSpec::Absolute;
                        layout.offset_left = Some(LengthSpec::Px(0.0));
                        layout.offset_right = Some(LengthSpec::Px(0.0));
                        layout.offset_top = Some(LengthSpec::Px(0.0));
                        layout.offset_bottom = Some(LengthSpec::Px(0.0));
                        layout.opacity = Some(BACKPLATE_OPACITY);
                        layout.pointer_events = Some(PointerEventsSpec::None);
                        layout.z_index = Some(0);
                    }),
            )?;
            cx.append_child(chrome, backplate)?;
            let strip = cx.create_detached_component(
                document,
                Stack::column(0.0).with_layout(|layout| {
                    layout.position = PositionSpec::Relative;
                    layout.width = Some(LengthSpec::Fill);
                    layout.min_width = Some(LengthSpec::Px(0.0));
                    layout.height = Some(LengthSpec::Px(MINI_PROGRESS_GIRTH));
                    layout.flex_shrink = Some(0.0);
                    layout.z_index = Some(1);
                    layout.hidden = true;
                }),
            )?;
            cx.append_child(chrome, strip)?;
            let row = cx.create_detached_component(
                document,
                Stack::row(0.0).with_layout(|layout| {
                    layout.width = Some(LengthSpec::Fill);
                    layout.min_width = Some(LengthSpec::Px(0.0));
                    layout.align_items = AlignSpec::Center;
                    layout.z_index = Some(1);
                }),
            )?;
            cx.append_child(chrome, row)?;
            let left = cx.create_detached_component(
                document,
                Stack::row(space::XS)
                    .gap_theme(nana_ui_core::SpacingStep::Xs)
                    .with_layout(|layout| {
                        layout.align_items = AlignSpec::Center;
                        layout.flex_shrink = Some(0.0);
                    }),
            )?;
            cx.append_child(row, left)?;
            let play = cx.create_detached_component(
                document,
                chrome_icon(snapshot.icons.play, labels.play.as_ref()),
            )?;
            cx.append_child(left, play)?;
            let mute = cx.create_detached_component(
                document,
                chrome_icon(snapshot.icons.volume, labels.mute.as_ref()),
            )?;
            cx.append_child(left, mute)?;
            let leading = cx.create_detached_component(
                document,
                Stack::row(space::XS)
                    .gap_theme(nana_ui_core::SpacingStep::Xs)
                    .with_layout(|layout| {
                        layout.align_items = AlignSpec::Center;
                        layout.flex_shrink = Some(0.0);
                    }),
            )?;
            cx.append_child(left, leading)?;
            let center = cx.create_detached_component(
                document,
                Stack::column(0.0).with_layout(|layout| {
                    layout.width = Some(LengthSpec::Fill);
                    layout.min_width = Some(LengthSpec::Px(0.0));
                    layout.flex_grow = Some(1.0);
                    layout.flex_shrink = Some(1.0);
                }),
            )?;
            cx.append_child(row, center)?;
            let mut time = Text::new("")
                .typography(nana_ui_core::TypeRole::Meta)
                .color(SemanticColorRole::Muted);
            Arc::make_mut(&mut time.style.layout).flex_shrink = Some(0.0);
            let time = cx.create_detached_component(document, time)?;
            cx.append_child(center, time)?;
            let mut seek = RangeField::new(0.0, 0.0, 1.0, 1.0)
                .show_value(false)
                .show_label(false)
                .size(ControlSize::Small)
                .label(Arc::clone(&labels.progress));
            fill_track(Arc::make_mut(&mut seek.style.layout));
            let seek = cx.create_detached_component(document, seek)?;
            cx.append_child(center, seek)?;
            let mut live_progress = Progress::new(1.0, 1.0);
            fill_track(Arc::make_mut(&mut live_progress.style.layout));
            let live_progress = cx.create_detached_component(document, live_progress)?;
            cx.append_child(center, live_progress)?;
            let mut time_duration = Text::new("")
                .typography(nana_ui_core::TypeRole::Meta)
                .color(SemanticColorRole::Muted);
            Arc::make_mut(&mut time_duration.style.layout).flex_shrink = Some(0.0);
            Arc::make_mut(&mut time_duration.style.layout).hidden = true;
            let time_duration = cx.create_detached_component(document, time_duration)?;
            cx.append_child(center, time_duration)?;
            let right = cx.create_detached_component(
                document,
                Stack::row(space::XS)
                    .gap_theme(nana_ui_core::SpacingStep::Xs)
                    .with_layout(|layout| {
                        layout.align_items = AlignSpec::Center;
                        layout.flex_shrink = Some(0.0);
                    }),
            )?;
            cx.append_child(row, right)?;
            let trailing = cx.create_detached_component(
                document,
                Stack::row(space::XS)
                    .gap_theme(nana_ui_core::SpacingStep::Xs)
                    .with_layout(|layout| {
                        layout.align_items = AlignSpec::Center;
                        layout.flex_shrink = Some(0.0);
                    }),
            )?;
            cx.append_child(right, trailing)?;
            let volume_group = cx.create_detached_component(
                document,
                Stack::row(0.0).with_layout(|layout| {
                    layout.align_items = AlignSpec::Center;
                    layout.flex_shrink = Some(0.0);
                }),
            )?;
            cx.append_child(right, volume_group)?;
            let volume_menu = cx.create_detached_component(
                document,
                Popover::new()
                    .trigger_icon(snapshot.icons.volume, labels.volume.as_ref())
                    .placement(PopoverPlacement::Top)
                    .width(VOLUME_POPOVER_WIDTH),
            )?;
            cx.append_child(volume_group, volume_menu)?;
            let volume = cx.create_detached_component(
                document,
                RangeField::new(100.0, 0.0, 100.0, 1.0)
                    .label(Arc::clone(&labels.volume))
                    .show_value(false)
                    .size(ControlSize::Small),
            )?;
            cx.append_child(volume_menu, volume)?;
            let settings_group = cx.create_detached_component(
                document,
                Stack::row(0.0).with_layout(|layout| {
                    layout.align_items = AlignSpec::Center;
                    layout.flex_shrink = Some(0.0);
                }),
            )?;
            cx.append_child(right, settings_group)?;
            let settings = cx.create_detached_component(
                document,
                ActionMenu::new()
                    .trigger_icon(snapshot.icons.settings, labels.settings.as_ref())
                    .placement(PopoverPlacement::Top),
            )?;
            cx.append_child(settings_group, settings)?;
            let fullscreen = cx.create_detached_component(
                document,
                chrome_icon(snapshot.icons.fullscreen, labels.fullscreen.as_ref()),
            )?;
            cx.append_child(right, fullscreen)?;
            let secondary_row = cx.create_detached_component(
                document,
                Stack::column(space::XS)
                    .gap_theme(nana_ui_core::SpacingStep::Xs)
                    .with_layout(|layout| {
                        layout.width = Some(LengthSpec::Fill);
                        layout.min_width = Some(LengthSpec::Px(0.0));
                        layout.padding_left = Some(LengthSpec::Px(space::XS));
                        layout.theme.padding_left =
                            Some(nana_ui_runtime::__framework::theme_intent::space(
                                nana_ui_core::SpacingStep::Xs,
                            ));
                        layout.padding_right = Some(LengthSpec::Px(space::XS));
                        layout.theme.padding_right =
                            Some(nana_ui_runtime::__framework::theme_intent::space(
                                nana_ui_core::SpacingStep::Xs,
                            ));
                        layout.padding_bottom = Some(LengthSpec::Px(space::XS));
                        layout.theme.padding_bottom =
                            Some(nana_ui_runtime::__framework::theme_intent::space(
                                nana_ui_core::SpacingStep::Xs,
                            ));
                        layout.z_index = Some(1);
                        layout.hidden = true;
                    }),
            )?;
            cx.append_child(chrome, secondary_row)?;
            let divider = cx.create_detached_component(document, Divider::horizontal())?;
            cx.append_child(secondary_row, divider)?;
            let secondary = cx.create_detached_component(
                document,
                Stack::row(space::XL)
                    .gap_theme(nana_ui_core::SpacingStep::Xl)
                    .with_layout(|layout| {
                        layout.width = Some(LengthSpec::Fill);
                        layout.min_width = Some(LengthSpec::Px(0.0));
                        layout.align_items = AlignSpec::Center;
                        layout.padding = Some(LengthSpec::Px(space::XS));
                        layout.theme.padding =
                            Some(nana_ui_runtime::__framework::theme_intent::space(
                                nana_ui_core::SpacingStep::Xs,
                            ));
                    }),
            )?;
            cx.append_child(secondary_row, secondary)?;

            cx.observe(play, bar, |_, _: &Activate, cx| {
                cx.emit(MediaTransportEvent::PlayPause);
            })?;
            cx.observe(seek, bar, |bar, event: &RangeChanged, cx| {
                if bar.source.is_none() {
                    bar.position = event.value;
                    cx.reassemble();
                }
                cx.emit(MediaTransportEvent::Seek(event.value));
            })?;
            cx.observe(seek, bar, |_, _: &RangeInput, cx| cx.reassemble())?;
            cx.observe(seek, bar, |_, event: &RangeDragging, cx| {
                cx.emit(if event.dragging {
                    MediaTransportEvent::SeekStarted
                } else {
                    MediaTransportEvent::SeekEnded
                });
            })?;
            cx.observe(volume, bar, |bar, event: &RangeInput, cx| {
                bar.volume = event.value;
                cx.reassemble();
                cx.emit(MediaTransportEvent::Volume(event.value));
            })?;
            cx.observe(fullscreen, bar, |_, _: &Activate, cx| {
                cx.emit(MediaTransportEvent::Fullscreen);
            })?;
            cx.observe(mute, bar, |bar, _: &Activate, cx| {
                cx.emit(MediaTransportEvent::Mute(!bar.muted));
            })?;
            cx.observe(volume_menu, bar, report_menu)?;
            cx.observe(settings, bar, report_menu)?;

            cx.update_component(bar, |bar, _| {
                bar.slots = MediaTransportSlots {
                    chrome: Some(chrome.stable_id()),
                    row: Some(row.stable_id()),
                    center: Some(center.stable_id()),
                    play: Some(play.stable_id()),
                    leading: Some(leading.stable_id()),
                    time: Some(time.stable_id()),
                    time_duration: Some(time_duration.stable_id()),
                    seek: Some(seek.stable_id()),
                    live_progress: Some(live_progress.stable_id()),
                    trailing: Some(trailing.stable_id()),
                    volume: Some(volume.stable_id()),
                    volume_menu: Some(volume_menu.stable_id()),
                    volume_group: Some(volume_group.stable_id()),
                    mute: Some(mute.stable_id()),
                    strip: Some(strip.stable_id()),
                    settings_group: Some(settings_group.stable_id()),
                    settings: Some(settings.stable_id()),
                    fullscreen: Some(fullscreen.stable_id()),
                    secondary: Some(secondary.stable_id()),
                    secondary_row: Some(secondary_row.stable_id()),
                };
                bar.applied = None;
            })?;
        }
        Self::place_content(cx, bar)?;
        Self::sync(cx, bar)?;
        Ok(created)
    }

    fn place_content(
        cx: &mut AppContext,
        bar: Entity<MediaTransportBar>,
    ) -> Result<(), FrameworkError> {
        let placements = cx.read(bar, |bar| {
            [
                (bar.slots.leading, bar.content.leading),
                (bar.slots.trailing, bar.content.trailing),
                (bar.slots.secondary, bar.content.secondary),
                (bar.slots.settings, bar.content.settings),
            ]
        })?;
        let mut mutations = MutationQueue::new();
        for (group, node) in placements {
            if let (Some(group), Some(node)) = (group, node)
                && cx
                    .world()
                    .node(node)
                    .is_some_and(|placed| placed.parent != Some(group))
            {
                mutations.insert(group, node, None);
            }
        }
        if !mutations.is_empty() {
            nana_ui_runtime::__framework::cx_commit_mutations(cx, mutations)?;
        }
        Ok(())
    }

    pub fn sync(cx: &mut AppContext, bar: Entity<MediaTransportBar>) -> Result<(), FrameworkError> {
        let snapshot = cx.read(bar, Clone::clone)?;
        Self::sync_auto_overlay(cx, bar, &snapshot)?;
        let source_time = snapshot
            .source
            .and_then(|source| cx.world().media_time(source));
        Self::note_media_bound_bar(cx, bar, snapshot.source.map(|_| source_time));
        let labels = snapshot.labels(cx.world().framework_strings());
        let slots = &snapshot.slots;
        let chrome = snapshot.chrome_layout();
        if snapshot.applied != Some(chrome) {
            Self::apply_chrome_layout(cx, slots, chrome)?;
            cx.update_component(bar, |bar, _| bar.applied = Some(chrome))?;
        }
        if let Some(play) = slots.play {
            let (icon, label) = if snapshot.playing {
                (snapshot.icons.pause, &labels.pause)
            } else {
                (snapshot.icons.play, &labels.play)
            };
            sync_icon_button(cx, play, icon, label, Some(snapshot.disabled))?;
        }
        let (position, duration) = media_time(&snapshot, source_time);
        let seek = slots.seek.map(Entity::<RangeField>::from_stable_id);
        let scrub = seek.and_then(|seek| {
            cx.read(seek, |range| range.dragging.map(|_| range.value))
                .ok()
                .flatten()
        });
        let shown = scrub.map_or(position, |value| value.min(duration));
        let stacked = snapshot.density == MediaTransportDensity::Stacked;
        if let Some(time) = slots.time {
            let time = Entity::<Text>::from_stable_id(time);
            let current = cx.read(time, |text| {
                (if stacked {
                    reads_clock(&text.value, shown)
                } else {
                    reads_time(&text.value, shown, duration)
                }) && text.style.layout.hidden == snapshot.live
            })?;
            if !current {
                cx.update_component(time, |text, _| {
                    text.value = if stacked {
                        media_clock(shown)
                    } else {
                        time_readout(shown, duration)
                    };
                    Arc::make_mut(&mut text.style.layout).hidden = snapshot.live;
                })?;
            }
        }
        if let Some(time_duration) = slots.time_duration {
            let time_duration = Entity::<Text>::from_stable_id(time_duration);
            let hidden = snapshot.live || !stacked;
            let current = cx.read(time_duration, |text| {
                reads_clock(&text.value, duration) && text.style.layout.hidden == hidden
            })?;
            if !current {
                cx.update_component(time_duration, |text, _| {
                    text.value = media_clock(duration);
                    Arc::make_mut(&mut text.style.layout).hidden = hidden;
                })?;
            }
        }
        if let Some(seek) = seek {
            let disabled = snapshot.disabled || snapshot.live || !snapshot.seekable;
            let maximum = duration.max(1.0);
            let stale = cx.read(seek, |range| {
                range.style.layout.hidden != snapshot.live
                    || range.disabled != disabled
                    || range.minimum != 0.0
                    || range.maximum != maximum
                    || range.markers != snapshot.markers
                    || (scrub.is_none() && range.value != position)
            })?;
            if stale {
                cx.update_component(seek, |range, _| {
                    Arc::make_mut(&mut range.style.layout).hidden = snapshot.live;
                    range.disabled = disabled;
                    range.minimum = 0.0;
                    range.maximum = maximum;
                    range.markers = Arc::clone(&snapshot.markers);
                    if scrub.is_none() {
                        range.value = position;
                    }
                })?;
            }
        }
        if let Some(live_progress) = slots.live_progress {
            let live_progress = Entity::<Progress>::from_stable_id(live_progress);
            if cx.read(live_progress, |progress| {
                progress.style.layout.hidden == snapshot.live
            })? {
                cx.update_component(live_progress, |progress, _| {
                    Arc::make_mut(&mut progress.style.layout).hidden = !snapshot.live;
                })?;
            }
        }
        if let Some(volume) = slots.volume {
            let volume = Entity::<RangeField>::from_stable_id(volume);
            let value = if snapshot.volume.is_finite() {
                snapshot.volume.clamp(0.0, 100.0)
            } else {
                0.0
            };
            let stale = cx.read(volume, |range| {
                range.disabled != snapshot.disabled
                    || (range.dragging.is_none() && range.value != value)
            })?;
            if stale {
                cx.update_component(volume, |range, _| {
                    range.disabled = snapshot.disabled;
                    if range.dragging.is_none() {
                        range.value = value;
                    }
                })?;
            }
        }
        let volume_icon = if snapshot.muted || snapshot.volume <= 0.0 {
            snapshot.icons.volume_muted
        } else {
            snapshot.icons.volume
        };
        if let Some(volume_menu) = slots.volume_menu {
            let volume_menu = Entity::<Popover>::from_stable_id(volume_menu);
            if cx.read(volume_menu, |menu| {
                menu.trigger_icon != Some(volume_icon) || menu.trigger != labels.volume
            })? {
                cx.update_component(volume_menu, |menu, _| {
                    menu.trigger_icon = Some(volume_icon);
                    menu.trigger = Arc::clone(&labels.volume);
                })?;
            }
        }
        if let Some(mute) = slots.mute {
            let label = if snapshot.muted {
                &labels.unmute
            } else {
                &labels.mute
            };
            sync_icon_button(cx, mute, volume_icon, label, Some(snapshot.disabled))?;
        }
        if let Some(fullscreen) = slots.fullscreen {
            let (icon, label) = if snapshot.fullscreen {
                (snapshot.icons.fullscreen_exit, &labels.fullscreen_exit)
            } else {
                (snapshot.icons.fullscreen, &labels.fullscreen)
            };
            sync_icon_button(cx, fullscreen, icon, label, None)?;
        }
        if let (Some(secondary), Some(secondary_row)) = (slots.secondary, slots.secondary_row) {
            let hidden = !Self::slot_has_visible_child(cx, secondary);
            if cx
                .world()
                .node_style(secondary_row)
                .is_some_and(|style| style.layout.hidden != hidden)
            {
                cx.update_component(Entity::<Stack>::from_stable_id(secondary_row), |row, _| {
                    *row = row.clone().with_layout(|layout| layout.hidden = hidden);
                })?;
            }
        }
        Ok(())
    }

    fn apply_chrome_layout(
        cx: &mut AppContext,
        slots: &MediaTransportSlots,
        chrome: ChromeLayout,
    ) -> Result<(), FrameworkError> {
        let stacks: [(Option<StableNodeId>, fn(ChromeLayout, &mut LayoutStyle)); 3] = [
            (slots.chrome, ChromeLayout::chrome),
            (slots.row, ChromeLayout::row),
            (slots.center, ChromeLayout::center),
        ];
        for (id, apply) in stacks {
            if let Some(id) = id {
                cx.update_component(Entity::<Stack>::from_stable_id(id), |stack, _| {
                    *stack = stack.clone().with_layout(|layout| apply(chrome, layout));
                })?;
            }
        }
        let mini = chrome.mini();
        Self::place_mini_controls(cx, slots, mini)?;
        type Hide = fn(&mut AppContext, StableNodeId, bool) -> Result<(), FrameworkError>;
        fn hide_group(
            cx: &mut AppContext,
            id: StableNodeId,
            hidden: bool,
        ) -> Result<(), FrameworkError> {
            cx.update_component(Entity::<Stack>::from_stable_id(id), |stack, _| {
                *stack = stack.clone().with_layout(|layout| layout.hidden = hidden);
            })
        }
        fn hide_button(
            cx: &mut AppContext,
            id: StableNodeId,
            hidden: bool,
        ) -> Result<(), FrameworkError> {
            cx.update_component(Entity::<IconButton>::from_stable_id(id), |button, _| {
                Arc::make_mut(&mut button.style.layout).hidden = hidden;
            })
        }
        let toggled: [(Option<StableNodeId>, bool, Hide); 6] = [
            (slots.settings_group, !chrome.settings, hide_group),
            (slots.volume_group, mini, hide_group),
            (slots.strip, !mini, hide_group),
            (slots.play, !chrome.play, hide_button),
            (slots.fullscreen, !chrome.fullscreen, hide_button),
            (slots.mute, !mini, hide_button),
        ];
        for (id, hidden, hide) in toggled {
            if let Some(id) = id {
                hide(cx, id, hidden)?;
            }
        }
        if !chrome.settings
            && let Some(settings) = slots.settings
        {
            let settings = Entity::<ActionMenu>::from_stable_id(settings);
            if cx.read(settings, |menu| menu.popover.open)? {
                cx.toggle_action_menu(settings)?;
            }
        }
        if mini && let Some(volume_menu) = slots.volume_menu {
            let volume_menu = Entity::<Popover>::from_stable_id(volume_menu);
            if cx.read(volume_menu, |menu| menu.open)? {
                cx.toggle_popover(volume_menu)?;
            }
        }
        if let Some(document) = slots.chrome.and_then(|id| cx.world().document_of(id))
            && let Some(focused) = cx.world().focused(document)
            && toggled
                .into_iter()
                .filter_map(|(id, hidden, _)| id.filter(|_| hidden))
                .any(|root| cx.world().is_descendant_or_self(focused, root))
        {
            cx.clear_focus(document)?;
        }
        Ok(())
    }

    fn place_mini_controls(
        cx: &mut AppContext,
        slots: &MediaTransportSlots,
        mini: bool,
    ) -> Result<(), FrameworkError> {
        let Some(MiniNodes {
            center,
            strip,
            left,
            right,
            leading,
            trailing,
            time,
            time_duration,
            seek,
            live_progress,
            volume,
            volume_menu,
        }) = Self::mini_nodes(cx, slots)
        else {
            return Ok(());
        };
        let moves = if mini {
            [
                (seek, strip, None),
                (live_progress, strip, None),
                (time, right, Some(trailing)),
                (volume, left, Some(leading)),
            ]
        } else {
            [
                (seek, center, Some(time_duration)),
                (live_progress, center, Some(time_duration)),
                (time, center, Some(seek)),
                (volume, volume_menu, None),
            ]
        };
        let mut mutations = MutationQueue::new();
        for (node, parent, before) in moves {
            if cx
                .world()
                .node(node)
                .is_some_and(|placed| placed.parent != Some(parent))
            {
                mutations.insert(parent, node, before);
            }
        }
        if !mutations.is_empty() {
            nana_ui_runtime::__framework::cx_commit_mutations(cx, mutations)?;
        }
        cx.update_component(Entity::<RangeField>::from_stable_id(seek), |range, _| {
            range.rail = mini.then_some(MINI_PROGRESS_GIRTH);
            let layout = Arc::make_mut(&mut range.style.layout);
            if mini {
                pin_across(layout, (MINI_PROGRESS_GIRTH - MINI_PROGRESS_HIT) / 2.0);
                layout.height = Some(LengthSpec::Px(MINI_PROGRESS_HIT));
                layout.flex_grow = None;
                layout.flex_shrink = None;
            } else {
                fill_track(layout);
            }
        })?;
        cx.update_component(
            Entity::<Progress>::from_stable_id(live_progress),
            |progress, _| {
                let layout = Arc::make_mut(&mut progress.style.layout);
                if mini {
                    pin_across(layout, (MINI_PROGRESS_GIRTH - PROGRESS_GIRTH) / 2.0);
                    layout.theme.offset_top = Some(
                        nana_ui_runtime::__framework::theme_intent::space(
                            nana_ui_core::SpacingStep::Sm,
                        )
                        .scaled(-0.5)
                        .offset(MINI_PROGRESS_GIRTH / 2.0),
                    );
                } else {
                    fill_track(layout);
                }
            },
        )?;
        let control = ControlSize::Medium.height_in(cx.world().theme_metrics());
        cx.update_component(Entity::<RangeField>::from_stable_id(volume), |range, _| {
            range.rail = mini.then_some(MINI_VOLUME_GIRTH);
            let layout = Arc::make_mut(&mut range.style.layout);
            if mini {
                layout.width = Some(LengthSpec::Px(control * 2.0));
                layout.min_width = Some(LengthSpec::Px(control * 1.5));
                layout.theme.width = Some(
                    nana_ui_core::ThemeExpr::token(nana_ui_core::ThemeToken::Control(
                        ControlSize::Medium,
                    ))
                    .scaled(2.0),
                );
                layout.theme.min_width = Some(
                    nana_ui_core::ThemeExpr::token(nana_ui_core::ThemeToken::Control(
                        ControlSize::Medium,
                    ))
                    .scaled(1.5),
                );
                layout.flex_shrink = Some(1.0);
            } else {
                layout.width = None;
                layout.min_width = None;
                layout.theme.width = None;
                layout.theme.min_width = None;
                layout.flex_shrink = None;
            }
        })?;
        cx.update_component(Entity::<Stack>::from_stable_id(left), |stack, _| {
            *stack = stack.clone().with_layout(|layout| {
                layout.flex_shrink = Some(if mini { 1.0 } else { 0.0 });
                layout.min_width = mini.then_some(LengthSpec::Px(0.0));
            });
        })?;
        Ok(())
    }

    fn mini_nodes(cx: &AppContext, slots: &MediaTransportSlots) -> Option<MiniNodes> {
        let (leading, trailing) = (slots.leading?, slots.trailing?);
        Some(MiniNodes {
            center: slots.center?,
            strip: slots.strip?,
            left: cx.world().parent_id(leading)?,
            right: cx.world().parent_id(trailing)?,
            leading,
            trailing,
            time: slots.time?,
            time_duration: slots.time_duration?,
            seek: slots.seek?,
            live_progress: slots.live_progress?,
            volume: slots.volume?,
            volume_menu: slots.volume_menu?,
        })
    }

    fn slot_has_visible_child(cx: &AppContext, slot: StableNodeId) -> bool {
        cx.world()
            .node(slot)
            .map(|node| {
                node.children.iter().any(|child| {
                    cx.world()
                        .node_style(*child)
                        .is_some_and(|style| !style.layout.hidden)
                })
            })
            .unwrap_or(false)
    }

    // -------------------------------------------------------------------------
    // Auto-overlay and overlay-visibility policy (moved from overlay_visibility & auto_overlay)
    // -------------------------------------------------------------------------

    pub fn sync_overlay_visibility(
        cx: &mut AppContext,
        bar: Entity<MediaTransportBar>,
        now: std::time::Instant,
        active: bool,
    ) -> Result<Option<std::time::Instant>, FrameworkError> {
        let (_, wakeup) = Self::step_overlay(
            cx,
            bar,
            OverlayStep {
                now,
                active,
                activity: None,
                conceal: false,
                focus_visible_only: false,
            },
        )?;
        Ok(wakeup)
    }

    pub(crate) fn step_overlay(
        cx: &mut AppContext,
        bar: Entity<MediaTransportBar>,
        step: OverlayStep,
    ) -> Result<(bool, Option<std::time::Instant>), FrameworkError> {
        let root = bar.stable_id();
        let document = cx
            .world()
            .document_of(root)
            .ok_or(FrameworkError::MissingView(root))?;
        let mut locks = Self::overlay_locks_with(cx, document, root, step.focus_visible_only);
        let menu_closed = cx.read(bar, |bar| bar.menu_was_open)? && !locks.menu_open;
        if menu_closed && locks.focused && !step.focus_visible_only {
            cx.clear_focus(document)?;
            locks = Self::overlay_locks_with(cx, document, root, false);
        }
        cx.update_component(bar, |bar, cx| {
            let before = bar.visibility.visible();
            if let Some(at) = step.activity {
                bar.visibility.activity(at);
            }
            if menu_closed {
                bar.visibility.activity(step.now);
            }
            bar.visibility.synchronize(step.now, step.active, locks);
            if step.conceal {
                bar.visibility.conceal(step.now);
            }
            bar.visibility.tick(step.now);
            bar.menu_was_open = locks.menu_open;
            bar.menu_toggled = false;
            report_visibility(before, bar, cx);
            (before != bar.visibility.visible(), bar.visibility.wakeup())
        })
    }

    pub fn reveal_overlay(
        cx: &mut AppContext,
        bar: Entity<MediaTransportBar>,
        now: std::time::Instant,
    ) -> Result<bool, FrameworkError> {
        cx.update_component(bar, |bar, cx| {
            let (before, shown) = (bar.visibility.wakeup(), bar.visibility.visible());
            let changed = bar.visibility.activity(now);
            report_visibility(shown, bar, cx);
            changed || before != bar.visibility.wakeup()
        })
    }

    pub fn conceal_overlay(
        cx: &mut AppContext,
        bar: Entity<MediaTransportBar>,
    ) -> Result<bool, FrameworkError> {
        cx.update_component(bar, |bar, cx| {
            let shown = bar.visibility.visible();
            let changed = bar.visibility.conceal(std::time::Instant::now());
            report_visibility(shown, bar, cx);
            changed
        })
    }

    pub fn overlay_wakeup(
        cx: &AppContext,
        bar: Entity<MediaTransportBar>,
    ) -> Result<Option<std::time::Instant>, FrameworkError> {
        cx.read(bar, |bar| bar.visibility.wakeup())
    }

    fn overlay_locks_with(
        cx: &AppContext,
        document: nana_ui_runtime::DocumentId,
        root: StableNodeId,
        focus_visible_only: bool,
    ) -> nana_ui_runtime::OverlayLocks {
        let focused = if focus_visible_only {
            cx.world().focus_visible(document)
        } else {
            cx.world().focused(document)
        };
        nana_ui_runtime::OverlayLocks {
            focused: focused.is_some_and(|focused| cx.world().is_descendant_or_self(focused, root)),
            dragging: cx
                .world()
                .pointer_captures(document)
                .into_iter()
                .any(|(_, owner)| cx.world().is_descendant_or_self(owner, root)),
            menu_open: Self::descendant_menu_open(cx, root),
            interaction: false,
        }
    }

    fn descendant_menu_open(cx: &AppContext, root: StableNodeId) -> bool {
        fn open<C: nana_ui_runtime::View>(
            cx: &AppContext,
            id: StableNodeId,
            read: fn(&C) -> bool,
        ) -> bool {
            cx.view_entity::<C>(id)
                .and_then(|entity| cx.read(entity, read).ok())
                .unwrap_or(false)
        }
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            if open::<ActionMenu>(cx, id, |menu| menu.popover.open)
                || open::<Popover>(cx, id, |popover| popover.open)
                || open::<nana_ui_runtime::Select>(cx, id, |select| select.menu.opened)
                || open::<nana_ui_runtime::Dropdown>(cx, id, |dropdown| dropdown.menu.opened)
                || open::<nana_ui_runtime::SearchDropdown>(cx, id, |dropdown| dropdown.menu.opened)
                || nana_ui_runtime::__framework::cx_is_overlay_open(cx, id)
            {
                return true;
            }
            stack.extend(
                cx.world()
                    .node(id)
                    .map_or_else(Vec::new, |node| node.children),
            );
        }
        false
    }

    pub(crate) fn sync_media_bound_bars(cx: &mut AppContext) -> Vec<StableNodeId> {
        use crate::internal::MediaBoundBar;
        use nana_ui_runtime::__framework::NodeSideBTree;
        let Some(bars) =
            nana_ui_runtime::__framework::cx_side_table::<NodeSideBTree<MediaBoundBar>>(cx)
        else {
            return Vec::new();
        };
        if bars.is_empty() {
            return Vec::new();
        }
        let mut moved = Vec::new();
        let mut gone = Vec::new();
        for (&bar, &MediaBoundBar(shown)) in bars.iter() {
            let Some(entity) = cx.view_entity::<MediaTransportBar>(bar) else {
                gone.push(bar);
                continue;
            };
            if !cx.world().is_mounted(bar) {
                continue;
            }
            let now = cx
                .read(entity, |bar| bar.source)
                .ok()
                .flatten()
                .and_then(|source| cx.world().media_time(source));
            if now != shown {
                moved.push(entity);
            }
        }
        if !gone.is_empty() {
            let bars =
                nana_ui_runtime::__framework::cx_side_table_mut::<NodeSideBTree<MediaBoundBar>>(cx);
            for bar in gone {
                bars.remove(&bar);
            }
        }
        moved
            .into_iter()
            .filter(|&bar| Self::sync(cx, bar).is_ok())
            .map(|bar| bar.stable_id())
            .collect()
    }

    pub(crate) fn note_media_bound_bar(
        cx: &mut AppContext,
        bar: Entity<MediaTransportBar>,
        shown: Option<Option<f64>>,
    ) {
        use crate::internal::MediaBoundBar;
        use nana_ui_runtime::__framework::NodeSideBTree;
        let bars =
            nana_ui_runtime::__framework::cx_side_table_mut::<NodeSideBTree<MediaBoundBar>>(cx);
        match shown {
            Some(shown) => {
                bars.insert(bar.stable_id(), MediaBoundBar(shown));
            }
            None => {
                bars.remove(&bar.stable_id());
            }
        }
    }

    pub(crate) fn sync_auto_overlay(
        cx: &mut AppContext,
        bar: Entity<MediaTransportBar>,
        snapshot: &MediaTransportBar,
    ) -> Result<(), FrameworkError> {
        use nana_ui_runtime::__framework::NodeSideBTree;
        let overlays =
            nana_ui_runtime::__framework::cx_side_table_mut::<NodeSideBTree<MediaAutoOverlay>>(cx);
        if !snapshot.auto_hide {
            overlays.remove(&bar.stable_id());
            return Ok(());
        }
        let active = snapshot.playing && !snapshot.disabled;
        let ran = overlays.entry(bar.stable_id()).or_default().active;
        if ran == Some(active) && !snapshot.menu_toggled {
            return Ok(());
        }
        if let Some(driver) = nana_ui_runtime::__framework::cx_capabilities(cx)
            .get::<nana_ui_runtime::__framework::hooks::AutoOverlayDriver>()
            .copied()
        {
            (driver.0)(cx, bar.stable_id(), None).map(drop)
        } else {
            Ok(())
        }
    }

    pub(crate) fn has_auto_overlays(cx: &AppContext) -> bool {
        use nana_ui_runtime::__framework::NodeSideBTree;
        nana_ui_runtime::__framework::cx_side_table::<NodeSideBTree<MediaAutoOverlay>>(cx)
            .is_some_and(|overlays| !overlays.is_empty())
    }

    pub(crate) fn auto_overlay_deadline(cx: &AppContext) -> Option<std::time::Duration> {
        use nana_ui_runtime::__framework::{NodeSideBTree, overlay_origin};
        nana_ui_runtime::__framework::cx_side_table::<NodeSideBTree<MediaAutoOverlay>>(cx)?
            .keys()
            .filter(|bar| cx.world().is_mounted(**bar))
            .filter_map(|bar| {
                cx.view_entity::<MediaTransportBar>(*bar)
                    .and_then(|bar| cx.read(bar, |bar| bar.visibility.wakeup()).ok())
                    .flatten()
            })
            .filter_map(|wakeup| wakeup.checked_duration_since(overlay_origin()))
            .min()
    }

    fn driven_bars(
        cx: &mut AppContext,
        document: Option<nana_ui_runtime::DocumentId>,
    ) -> Vec<Entity<MediaTransportBar>> {
        use nana_ui_runtime::__framework::NodeSideBTree;
        let Some(overlays) =
            nana_ui_runtime::__framework::cx_side_table::<NodeSideBTree<MediaAutoOverlay>>(cx)
        else {
            return Vec::new();
        };
        let mut bars = Vec::new();
        let mut gone = Vec::new();
        for &bar in overlays.keys() {
            let Some(entity) = cx.view_entity::<MediaTransportBar>(bar) else {
                gone.push(bar);
                continue;
            };
            if document.is_none_or(|document| cx.world().document_of(bar) == Some(document))
                && cx.world().is_mounted(bar)
            {
                bars.push(entity);
            }
        }
        if !gone.is_empty() {
            let overlays = nana_ui_runtime::__framework::cx_side_table_mut::<
                NodeSideBTree<MediaAutoOverlay>,
            >(cx);
            for bar in gone {
                overlays.remove(&bar);
            }
        }
        bars
    }

    pub(crate) fn route_auto_overlays(
        cx: &mut AppContext,
        document: nana_ui_runtime::DocumentId,
        activity: nana_ui_runtime::__framework::OverlayActivity,
    ) {
        use nana_ui_runtime::__framework::{NodeSideBTree, OverlayActivity, overlay_origin};
        let now = overlay_origin() + cx.animation_now();
        for bar in Self::driven_bars(cx, Some(document)) {
            let reveal = match activity {
                OverlayActivity::Pointer { x, y, target } => Some(Self::over_stage(
                    cx,
                    document,
                    bar.stable_id(),
                    x,
                    y,
                    target,
                )),
                OverlayActivity::Key => Some(true),
                OverlayActivity::Leave => Some(false),
                OverlayActivity::None => None,
            };
            if reveal != Some(false)
                && cx
                    .read(bar, |bar| bar.visibility.counting_down())
                    .unwrap_or(false)
            {
                if reveal == Some(true)
                    && let Some(driven) = nana_ui_runtime::__framework::cx_side_table_mut::<
                        NodeSideBTree<MediaAutoOverlay>,
                    >(cx)
                    .get_mut(&bar.stable_id())
                {
                    driven.activity = Some(now);
                }
                continue;
            }
            if let Some(driver) = nana_ui_runtime::__framework::cx_capabilities(cx)
                .get::<nana_ui_runtime::__framework::hooks::AutoOverlayDriver>()
                .copied()
            {
                let _ = (driver.0)(cx, bar.stable_id(), reveal);
            }
        }
    }

    pub(crate) fn drive_due_auto_overlays(cx: &mut AppContext) -> Vec<StableNodeId> {
        let now = nana_ui_runtime::__framework::overlay_origin() + cx.animation_now();
        let mut flipped = Vec::new();
        for bar in Self::driven_bars(cx, None) {
            let due = cx
                .read(bar, |bar| {
                    bar.visibility.wakeup().is_some_and(|wakeup| wakeup <= now)
                })
                .unwrap_or(false);
            if due
                && nana_ui_runtime::__framework::cx_capabilities(cx)
                    .get::<nana_ui_runtime::__framework::hooks::AutoOverlayDriver>()
                    .copied()
                    .is_some_and(|driver| (driver.0)(cx, bar.stable_id(), None).unwrap_or(false))
            {
                flipped.push(bar.stable_id());
            }
        }
        flipped
    }

    pub(crate) fn drive_auto_overlay(
        cx: &mut AppContext,
        bar: Entity<MediaTransportBar>,
        reveal: Option<bool>,
    ) -> Result<bool, FrameworkError> {
        use nana_ui_runtime::__framework::{NodeSideBTree, overlay_origin};
        let now = overlay_origin() + cx.animation_now();
        let (active, concealed) = cx.read(bar, |bar| {
            (bar.playing && !bar.disabled, bar.visibility.concealed())
        })?;
        let noted =
            nana_ui_runtime::__framework::cx_side_table_mut::<NodeSideBTree<MediaAutoOverlay>>(cx)
                .get_mut(&bar.stable_id())
                .and_then(|driven| {
                    driven.active = Some(active);
                    driven.activity.take()
                });
        let (flipped, _) = Self::step_overlay(
            cx,
            bar,
            OverlayStep {
                now,
                active,
                activity: if reveal == Some(true) {
                    Some(now)
                } else {
                    noted
                },
                conceal: reveal.map_or(concealed, |reveal| !reveal),
                focus_visible_only: true,
            },
        )?;
        Ok(flipped)
    }

    fn over_stage(
        cx: &AppContext,
        document: nana_ui_runtime::DocumentId,
        bar: StableNodeId,
        x: f32,
        y: f32,
        target: Option<StableNodeId>,
    ) -> bool {
        let stage = cx.world().parent_id(bar).unwrap_or(bar);
        if !nana_ui_runtime::__framework::world_pointer_layout_position(cx.world(), stage, x, y)
            .zip(cx.world().layout_box(stage))
            .is_some_and(|((x, y), frame)| frame.contains(x, y))
        {
            return false;
        }
        match target.or_else(|| cx.world().hit_test(document, x, y)) {
            Some(hit) => cx.world().is_descendant_or_self(hit, stage),
            None => true,
        }
    }
}

#[derive(Default)]
struct MediaAutoOverlay {
    active: Option<bool>,
    activity: Option<std::time::Instant>,
}

impl nana_ui_runtime::__framework::DespawnTable for MediaAutoOverlay {
    fn forget_nodes(&mut self, _: &std::collections::HashSet<StableNodeId>) {}
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct OverlayStep {
    pub now: std::time::Instant,
    pub active: bool,
    pub activity: Option<std::time::Instant>,
    pub conceal: bool,
    pub focus_visible_only: bool,
}

fn report_visibility(
    before: bool,
    bar: &mut MediaTransportBar,
    cx: &mut nana_ui_runtime::ViewContext<'_, MediaTransportBar>,
) {
    let visible = bar.visibility.visible();
    bar.visibility.transition_finished(visible);
    if visible != before {
        cx.emit(nana_ui_runtime::OverlayVisibilityChanged { visible });
    }
}

/// See [`AppContext::mini_nodes`].
struct MiniNodes {
    center: StableNodeId,
    strip: StableNodeId,
    /// The row's groups before and after the readout column: play, mute
    /// and leading; trailing, volume, settings and fullscreen.
    left: StableNodeId,
    right: StableNodeId,
    leading: StableNodeId,
    trailing: StableNodeId,
    time: StableNodeId,
    time_duration: StableNodeId,
    seek: StableNodeId,
    live_progress: StableNodeId,
    volume: StableNodeId,
    volume_menu: StableNodeId,
}

/// A progress track filling the rest of the readout column, as assembled.
fn fill_track(layout: &mut LayoutStyle) {
    layout.position = PositionSpec::default();
    layout.offset_left = None;
    layout.offset_right = None;
    layout.offset_top = None;
    layout.theme.offset_top = None;
    layout.height = None;
    layout.width = Some(LengthSpec::Fill);
    layout.min_width = Some(LengthSpec::Px(0.0));
    layout.flex_grow = Some(1.0);
    layout.flex_shrink = Some(1.0);
}

/// A track pinned across its positioned parent, `top` below its top edge.
fn pin_across(layout: &mut LayoutStyle, top: f32) {
    layout.theme.offset_top = None;
    layout.position = PositionSpec::Absolute;
    layout.offset_left = Some(LengthSpec::Px(0.0));
    layout.offset_right = Some(LengthSpec::Px(0.0));
    layout.offset_top = Some(LengthSpec::Px(top));
}

/// The bar's own menus opening and closing, as the bar's events. A bar the
/// runtime drives runs its policy at once: an open menu holds it, and its
/// idle timer restarts when the menu closes.
fn report_menu(
    bar: &mut MediaTransportBar,
    event: &nana_ui_runtime::PopoverToggled,
    cx: &mut nana_ui_runtime::ViewContext<'_, MediaTransportBar>,
) {
    if bar.auto_hide {
        bar.menu_toggled = true;
        cx.reassemble();
    }
    cx.emit(if event.open {
        MediaTransportEvent::MenuOpened
    } else {
        MediaTransportEvent::MenuClosed
    });
}

/// Writes an icon button's glyph, label (and tooltip), and optionally its
/// disabled flag, only when one of them changed.
fn sync_icon_button(
    cx: &mut AppContext,
    id: StableNodeId,
    icon: Icon,
    label: &Arc<str>,
    disabled: Option<bool>,
) -> Result<(), FrameworkError> {
    let button = Entity::<IconButton>::from_stable_id(id);
    let stale = cx.read(button, |button| {
        button.icon != icon
            || button.label != *label
            || disabled.is_some_and(|disabled| button.disabled != disabled)
    })?;
    if !stale {
        return Ok(());
    }
    cx.update_component(button, |button, _| {
        button.icon = icon;
        if button.label != *label {
            button.label = Arc::clone(label);
            button.tooltip = Some(nana_ui_runtime::IconButtonTooltip {
                label: Arc::clone(label),
                config: Default::default(),
            });
        }
        if let Some(disabled) = disabled {
            button.disabled = disabled;
        }
    })
}

fn chrome_icon(icon: Icon, label: &str) -> IconButton {
    IconButton::new(icon, label)
        .size(ControlSize::Small)
        .with_tooltip(label)
}

/// `(position, duration)` shared by the readout and the seek range. Non-finite
/// or negative seconds become zero; a position past the end clamps to it. A
/// bound bar's position is its source's resource time; a source without a
/// mapping reads as the start.
fn media_time(bar: &MediaTransportBar, source_time: Option<f64>) -> (f64, f64) {
    let seconds = |value: f64| {
        if value.is_finite() {
            value.max(0.0)
        } else {
            0.0
        }
    };
    let duration = seconds(bar.duration);
    let position = match bar.source {
        Some(_) => source_time.unwrap_or(0.0),
        None => bar.position,
    };
    (seconds(position).min(duration), duration)
}

fn time_readout(position: f64, duration: f64) -> String {
    format!("{} / {}", Clock(position), Clock(duration))
}

/// Whether `text` already reads [`time_readout`], checked without allocating.
fn reads_time(text: &str, position: f64, duration: f64) -> bool {
    reads_formatted(
        text,
        format_args!("{} / {}", Clock(position), Clock(duration)),
    )
}

fn reads_clock(text: &str, seconds: f64) -> bool {
    reads_formatted(text, format_args!("{}", Clock(seconds)))
}

fn reads_formatted(text: &str, expected: std::fmt::Arguments<'_>) -> bool {
    struct Prefix<'a>(Option<&'a str>);
    impl std::fmt::Write for Prefix<'_> {
        fn write_str(&mut self, piece: &str) -> std::fmt::Result {
            self.0 = self.0.and_then(|rest| rest.strip_prefix(piece));
            Ok(())
        }
    }
    let mut rest = Prefix(Some(text));
    let _ = std::fmt::write(&mut rest, expected);
    rest.0 == Some("")
}

/// Whole seconds as `m:ss`, or `h:mm:ss` from one hour on. Non-finite or
/// negative input reads as `0:00`.
pub fn media_clock(seconds: f64) -> String {
    Clock(seconds).to_string()
}

struct Clock(f64);

impl std::fmt::Display for Clock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let total = if self.0.is_finite() {
            self.0.max(0.0) as u64
        } else {
            0
        };
        let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
        if hours > 0 {
            write!(f, "{hours}:{minutes:02}:{seconds:02}")
        } else {
            write!(f, "{minutes}:{seconds:02}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_core::UI_METRICS;
    use nana_ui_runtime::DocumentId;
    use std::sync::{Arc as StdArc, Mutex};

    fn document() -> DocumentId {
        DocumentId::new(1).unwrap()
    }

    #[test]
    fn empty_secondary_stays_a_single_row_until_a_child_is_appended() {
        let mut cx = AppContext::new();
        let bar = cx
            .create_component(document(), MediaTransportBar::new())
            .unwrap();
        assert!(MediaTransportBar::assemble(&mut cx, bar).unwrap());
        let slots = cx.read(bar, |bar| bar.slots().clone()).unwrap();
        let row = slots.secondary_row.unwrap();
        assert!(
            cx.world().node_style(row).unwrap().layout.hidden,
            "no extras means one row"
        );

        let extra = cx
            .create_detached_component(document(), Stack::row(0.0))
            .unwrap();
        cx.append_child(
            Entity::<Stack>::from_stable_id(slots.secondary.unwrap()),
            extra,
        )
        .unwrap();
        MediaTransportBar::sync(&mut cx, bar).unwrap();
        assert!(
            !cx.world().node_style(row).unwrap().layout.hidden,
            "a visible child opens the second row"
        );

        cx.update_component(extra, |stack, _| {
            *stack = stack.clone().with_layout(|layout| layout.hidden = true);
        })
        .unwrap();
        MediaTransportBar::sync(&mut cx, bar).unwrap();
        assert!(
            cx.world().node_style(row).unwrap().layout.hidden,
            "hiding every extra collapses the bar"
        );
    }

    #[test]
    fn live_hides_seek_and_shows_a_meter() {
        let mut cx = AppContext::new();
        let bar = cx
            .create_component(document(), MediaTransportBar::new().live(true))
            .unwrap();
        MediaTransportBar::assemble(&mut cx, bar).unwrap();
        let slots = cx.read(bar, |bar| bar.slots().clone()).unwrap();
        assert!(
            cx.world()
                .node_style(slots.seek.unwrap())
                .unwrap()
                .layout
                .hidden
        );
        assert!(
            cx.world()
                .node_style(slots.time.unwrap())
                .unwrap()
                .layout
                .hidden
        );
        assert!(
            !cx.world()
                .node_style(slots.live_progress.unwrap())
                .unwrap()
                .layout
                .hidden
        );
    }

    #[test]
    fn transport_events_are_the_same_for_both_densities() {
        for density in [
            MediaTransportDensity::Regular,
            MediaTransportDensity::Compact,
            MediaTransportDensity::Mini,
        ] {
            let mut cx = AppContext::new();
            let bar = cx
                .create_component(document(), MediaTransportBar::new().density(density))
                .unwrap();
            MediaTransportBar::assemble(&mut cx, bar).unwrap();
            cx.update_component(bar, |bar, _| bar.duration = 120.0)
                .unwrap();
            let slots = cx.read(bar, |bar| bar.slots().clone()).unwrap();
            let seen = StdArc::new(Mutex::new(Vec::new()));
            let out = StdArc::clone(&seen);
            cx.on(bar, move |_, event: &MediaTransportEvent, _| {
                out.lock().unwrap().push(*event);
            })
            .unwrap();
            cx.activate_icon_button(Entity::from_stable_id(slots.play.unwrap()))
                .unwrap();
            RangeField::set_value(&mut cx, Entity::from_stable_id(slots.seek.unwrap()), 12.0)
                .unwrap();
            let volume = Entity::<RangeField>::from_stable_id(slots.volume.unwrap());
            RangeField::adjust(
                &mut cx,
                volume,
                nana_ui_runtime::RangeAdjustment::PageDecrement,
            )
            .unwrap();
            let level = cx.read(volume, |range| range.value).unwrap();
            assert_eq!(
                *seen.lock().unwrap(),
                vec![
                    MediaTransportEvent::PlayPause,
                    MediaTransportEvent::Seek(12.0),
                    MediaTransportEvent::Volume(level),
                ],
                "{density:?}"
            );
            assert_eq!(
                cx.read(volume, |range| range.value).unwrap(),
                level,
                "{density:?}: the step holds until the host syncs its volume"
            );
        }
    }

    fn sync_time(
        cx: &mut AppContext,
        bar: Entity<MediaTransportBar>,
        position: f64,
        duration: f64,
    ) {
        cx.update_component(bar, |bar, _| {
            bar.position = position;
            bar.duration = duration;
        })
        .unwrap();
        MediaTransportBar::sync(cx, bar).unwrap();
    }

    fn readout(cx: &AppContext, slots: &MediaTransportSlots) -> String {
        cx.world().text(slots.time.unwrap()).unwrap().to_owned()
    }

    fn seek_value(cx: &AppContext, slots: &MediaTransportSlots) -> f64 {
        cx.read(
            Entity::<RangeField>::from_stable_id(slots.seek.unwrap()),
            |range| range.value,
        )
        .unwrap()
    }

    #[test]
    fn time_readout_follows_position_and_duration() {
        let mut cx = AppContext::new();
        let bar = cx
            .create_component(document(), MediaTransportBar::new())
            .unwrap();
        MediaTransportBar::assemble(&mut cx, bar).unwrap();
        let slots = cx.read(bar, |bar| bar.slots().clone()).unwrap();

        sync_time(&mut cx, bar, 12.0, 120.0);
        assert_eq!(readout(&cx, &slots), "0:12 / 2:00");
        sync_time(&mut cx, bar, 12.7, 120.0);
        assert_eq!(readout(&cx, &slots), "0:12 / 2:00");
        sync_time(&mut cx, bar, 13.0, 120.0);
        assert_eq!(readout(&cx, &slots), "0:13 / 2:00");

        sync_time(&mut cx, bar, 500.0, 120.0);
        assert_eq!(readout(&cx, &slots), "2:00 / 2:00");
        assert_eq!(seek_value(&cx, &slots), 120.0);

        let generation = cx.world().generation();
        MediaTransportBar::sync(&mut cx, bar).unwrap();
        assert_eq!(cx.world().generation(), generation);
    }

    #[test]
    fn stacked_clocks_follow_seek_and_density_without_reassembly() {
        let mut cx = AppContext::new();
        let bar = cx
            .create_component(
                document(),
                MediaTransportBar::new().density(MediaTransportDensity::Stacked),
            )
            .unwrap();
        MediaTransportBar::assemble(&mut cx, bar).unwrap();
        let slots = cx.read(bar, |bar| bar.slots().clone()).unwrap();
        sync_time(&mut cx, bar, 61.0, 3725.0);
        let duration = slots.time_duration.unwrap();
        assert_eq!(readout(&cx, &slots), "1:01");
        assert_eq!(cx.world().text(duration).unwrap(), "1:02:05");
        RangeField::set_value(&mut cx, Entity::from_stable_id(slots.seek.unwrap()), 90.0).unwrap();
        assert_eq!(readout(&cx, &slots), "1:30");
        cx.update_component(bar, |bar, _| bar.density = MediaTransportDensity::Compact)
            .unwrap();
        assert_eq!(readout(&cx, &slots), "1:30 / 1:02:05");
        assert!(cx.world().node_style(duration).unwrap().layout.hidden);
        cx.update_component(bar, |bar, _| bar.density = MediaTransportDensity::Stacked)
            .unwrap();
        assert_eq!(readout(&cx, &slots), "1:30");
        assert!(!cx.world().node_style(duration).unwrap().layout.hidden);
        cx.update_component(bar, |bar, _| bar.live = true).unwrap();
        assert!(cx.world().node_style(duration).unwrap().layout.hidden);
        assert!(
            cx.world()
                .node_style(slots.time.unwrap())
                .unwrap()
                .layout
                .hidden
        );
    }

    #[test]
    fn leaving_live_shows_the_current_readout() {
        let mut cx = AppContext::new();
        let bar = cx
            .create_component(document(), MediaTransportBar::new().live(true))
            .unwrap();
        MediaTransportBar::assemble(&mut cx, bar).unwrap();
        let slots = cx.read(bar, |bar| bar.slots().clone()).unwrap();
        let time = slots.time.unwrap();

        sync_time(&mut cx, bar, 30.0, 90.0);
        assert!(cx.world().node_style(time).unwrap().layout.hidden);

        cx.update_component(bar, |bar, _| bar.live = false).unwrap();
        MediaTransportBar::sync(&mut cx, bar).unwrap();
        assert!(!cx.world().node_style(time).unwrap().layout.hidden);
        assert_eq!(readout(&cx, &slots), "0:30 / 1:30");
    }

    #[test]
    fn readout_handles_hours_and_invalid_seconds() {
        let mut cx = AppContext::new();
        let bar = cx
            .create_component(document(), MediaTransportBar::new())
            .unwrap();
        MediaTransportBar::assemble(&mut cx, bar).unwrap();
        let slots = cx.read(bar, |bar| bar.slots().clone()).unwrap();

        sync_time(&mut cx, bar, 3600.0, 3725.0);
        assert_eq!(readout(&cx, &slots), "1:00:00 / 1:02:05");

        sync_time(&mut cx, bar, f64::NAN, f64::INFINITY);
        assert_eq!(readout(&cx, &slots), "0:00 / 0:00");
        assert_eq!(seek_value(&cx, &slots), 0.0);

        sync_time(&mut cx, bar, -5.0, 60.0);
        assert_eq!(readout(&cx, &slots), "0:00 / 1:00");
        assert_eq!(seek_value(&cx, &slots), 0.0);
    }

    #[test]
    fn scrubbing_previews_the_dragged_position() {
        let mut cx = AppContext::new();
        let bar = cx
            .create_component(document(), MediaTransportBar::new())
            .unwrap();
        MediaTransportBar::assemble(&mut cx, bar).unwrap();
        let slots = cx.read(bar, |bar| bar.slots().clone()).unwrap();
        let seek = Entity::<RangeField>::from_stable_id(slots.seek.unwrap());
        sync_time(&mut cx, bar, 12.0, 120.0);

        cx.update_component(seek, |range, _| {
            range.dragging = Some(crate::RangeDragState::new(1, 12.0));
            range.value = 45.0;
        })
        .unwrap();
        sync_time(&mut cx, bar, 13.0, 120.0);
        assert_eq!(readout(&cx, &slots), "0:45 / 2:00");
        assert_eq!(seek_value(&cx, &slots), 45.0);

        cx.update_component(seek, |range, _| range.dragging = None)
            .unwrap();
        sync_time(&mut cx, bar, 45.0, 120.0);
        assert_eq!(readout(&cx, &slots), "0:45 / 2:00");
    }

    const STAGE_WIDTH: f32 = 1200.0;
    const STAGE_HEIGHT: f32 = 600.0;
    const SIBLING_HEIGHT: f32 = 100.0;

    struct Stage {
        cx: AppContext,
        sibling: Entity<Stack>,
        bar: Entity<MediaTransportBar>,
    }

    impl Stage {
        fn new(document: DocumentId, bar: MediaTransportBar) -> Self {
            let mut cx = AppContext::new();
            let root = cx
                .create_component(
                    document,
                    Stack::column(0.0).with_layout(|layout| {
                        layout.width = Some(LengthSpec::Px(STAGE_WIDTH));
                        layout.height = Some(LengthSpec::Px(STAGE_HEIGHT));
                    }),
                )
                .unwrap();
            let sibling = cx
                .create_detached_component(
                    document,
                    Stack::column(0.0).with_layout(|layout| {
                        layout.width = Some(LengthSpec::Fill);
                        layout.height = Some(LengthSpec::Px(SIBLING_HEIGHT));
                        layout.flex_shrink = Some(0.0);
                    }),
                )
                .unwrap();
            cx.append_child(root, sibling).unwrap();
            let bar = cx.create_detached_component(document, bar).unwrap();
            cx.append_child(root, bar).unwrap();
            MediaTransportBar::assemble(&mut cx, bar).unwrap();
            let mut stage = Self { cx, sibling, bar };
            stage.layout(document);
            stage
        }

        fn layout(&mut self, document: DocumentId) {
            let texts: Vec<_> = self.slots().time.into_iter().collect();
            self.cx
                .shape_text(&texts, &mut nana_ui_runtime::MeasureTextShaper)
                .unwrap();
            self.cx
                .layout_document(
                    document,
                    nana_ui_runtime::LayoutViewport::new(STAGE_WIDTH, STAGE_HEIGHT),
                )
                .unwrap();
        }

        fn slots(&self) -> MediaTransportSlots {
            self.cx.read(self.bar, |bar| bar.slots().clone()).unwrap()
        }

        fn frame(&self, id: StableNodeId) -> nana_ui_runtime::LayoutBox {
            nana_ui_runtime::__framework::world_component_layout_box(self.cx.world(), id).unwrap()
        }

        fn hidden(&self, id: StableNodeId) -> bool {
            self.cx.world().node_style(id).unwrap().layout.hidden
        }
    }

    fn assert_close(actual: f32, expected: f32, what: &str) {
        assert!(
            (actual - expected).abs() < 0.5,
            "{what}: {actual} != {expected}"
        );
    }

    #[test]
    fn overlay_floats_on_the_parent_bottom_edge_for_both_densities() {
        let mut heights = Vec::new();
        for density in [
            MediaTransportDensity::Regular,
            MediaTransportDensity::Compact,
        ] {
            let stage = Stage::new(document(), MediaTransportBar::new().density(density));
            let slots = stage.slots();
            let bar = stage.frame(stage.bar.stable_id());
            let chrome = stage.frame(slots.chrome.unwrap());
            assert_close(
                bar.y + bar.height,
                STAGE_HEIGHT - BAR_MARGIN,
                "overlay bottom edge",
            );
            assert_close(
                stage.frame(stage.sibling.stable_id()).y,
                0.0,
                "an overlay does not move siblings",
            );
            assert_close(chrome.width, BAR_MAX_WIDTH, "overlay keeps max_width");
            assert_close(
                chrome.x,
                (STAGE_WIDTH - BAR_MAX_WIDTH) / 2.0,
                "overlay centers the chrome",
            );
            heights.push(chrome.height);
        }
        let compact = heights[1];
        assert!(
            compact < heights[0],
            "compact is shorter than regular: {heights:?}"
        );
        assert_close(
            compact + BAR_MARGIN,
            UI_METRICS.small_control_height() + space::SM * 2.0 + BAR_MARGIN,
            "a compact overlay is one control row plus its margin",
        );
    }

    #[test]
    fn inline_takes_its_height_in_the_parent_flow_for_both_densities() {
        for density in [
            MediaTransportDensity::Regular,
            MediaTransportDensity::Compact,
        ] {
            let stage = Stage::new(
                document(),
                MediaTransportBar::new()
                    .density(density)
                    .placement(MediaTransportPlacement::Inline),
            );
            let slots = stage.slots();
            let bar = stage.frame(stage.bar.stable_id());
            let chrome = stage.frame(slots.chrome.unwrap());
            assert_close(bar.y, SIBLING_HEIGHT, "inline follows its sibling");
            assert!(chrome.height > 0.0);
            assert_close(bar.height, chrome.height, "inline is as tall as its chrome");
            assert_close(chrome.width, STAGE_WIDTH, "inline fills the parent width");
            let layout = &stage
                .cx
                .world()
                .node_style(stage.bar.stable_id())
                .unwrap()
                .layout;
            assert_ne!(layout.position, PositionSpec::Absolute);
            assert_eq!(layout.offset_bottom, None);
        }
    }

    #[test]
    fn compact_is_one_row_with_settings_and_fullscreen_hidden_by_default() {
        let stage = Stage::new(
            document(),
            MediaTransportBar::new().density(MediaTransportDensity::Compact),
        );
        let slots = stage.slots();
        let time = stage.frame(slots.time.unwrap());
        let seek = stage.frame(slots.seek.unwrap());
        assert!(
            time.x + time.width <= seek.x,
            "readout sits beside the range"
        );
        assert_close(
            time.y + time.height / 2.0,
            seek.y + seek.height / 2.0,
            "readout and range share one row",
        );
        assert!(stage.hidden(slots.settings_group.unwrap()));
        assert!(stage.hidden(slots.fullscreen.unwrap()));
        assert!(stage.hidden(slots.secondary_row.unwrap()));

        let regular = Stage::new(document(), MediaTransportBar::new());
        let slots = regular.slots();
        let time = regular.frame(slots.time.unwrap());
        assert!(
            time.y + time.height <= regular.frame(slots.seek.unwrap()).y,
            "regular keeps the readout above the range"
        );
        assert!(!regular.hidden(slots.settings_group.unwrap()));
        assert!(!regular.hidden(slots.fullscreen.unwrap()));
    }

    #[test]
    fn mini_draws_a_thin_seek_rail_whose_pointer_band_reaches_over_the_stage() {
        let mut stage = Stage::new(document(), MediaTransportBar::new().mini());
        let trailing = stage
            .cx
            .create_detached_component(document(), chrome_icon(Icons::Close, "回到播放"))
            .unwrap();
        let trailing_slot = stage.cx.read(stage.bar, |bar| bar.trailing()).unwrap();
        stage
            .cx
            .append_child(trailing_slot.unwrap(), trailing)
            .unwrap();
        stage
            .cx
            .update_component(stage.bar, |bar, _| bar.duration = 120.0)
            .unwrap();
        stage.layout(document());
        let slots = stage.slots();
        let world = stage.cx.world();
        assert!(!stage.hidden(slots.strip.unwrap()));
        assert!(stage.hidden(slots.center.unwrap()));
        assert!(stage.hidden(slots.volume_group.unwrap()));
        assert!(stage.hidden(slots.settings_group.unwrap()));
        assert!(stage.hidden(slots.fullscreen.unwrap()));
        assert!(!stage.hidden(slots.mute.unwrap()));

        let strip = stage.frame(slots.strip.unwrap());
        let seek = stage.frame(slots.seek.unwrap());
        let sibling = stage.frame(stage.sibling.stable_id());
        assert_close(strip.height, MINI_PROGRESS_GIRTH, "the drawn rail");
        assert_close(strip.y, sibling.y + sibling.height, "the rail tops the bar");
        assert_close(seek.height, MINI_PROGRESS_HIT, "the pointer band");
        assert_close(
            seek.y + seek.height / 2.0,
            strip.y + strip.height / 2.0,
            "the band is centred on the rail",
        );
        assert_close(seek.width, strip.width, "the rail spans the bar");
        assert!(matches!(
            world.widget_visual_as::<crate::RangeVisual>(slots.seek.unwrap()),
            Some(crate::RangeVisual {
                rail: Some(MINI_PROGRESS_GIRTH),
                ..
            })
        ));
        let x = seek.x + seek.width / 2.0;
        stage.cx.rebuild_hit_test(document());
        let world = stage.cx.world();
        for y in [strip.y - 6.0, strip.y + 1.0] {
            assert_eq!(
                world.hit_test(document(), x, y),
                slots.seek,
                "a press at {y} over the stage edge seeks"
            );
        }

        let center_y = |id: StableNodeId| {
            let frame = stage.frame(id);
            frame.y + frame.height / 2.0
        };
        let play = stage.frame(slots.play.unwrap());
        let mute = stage.frame(slots.mute.unwrap());
        let volume = stage.frame(slots.volume.unwrap());
        let time = stage.frame(slots.time.unwrap());
        let trailing_frame = stage.frame(trailing.stable_id());
        assert!(
            play.y >= strip.y + strip.height,
            "controls sit below the rail"
        );
        assert!(play.x < mute.x && mute.x < volume.x, "play, mute, volume");
        assert!(volume.x + volume.width <= time.x, "volume before the time");
        assert!(
            time.x + time.width <= trailing_frame.x,
            "time before the trailing slot"
        );
        let chrome = stage.frame(slots.chrome.unwrap());
        assert_close(
            trailing_frame.x + trailing_frame.width,
            chrome.x + chrome.width - space::MD,
            "the time and trailing slot sit at the row's far end",
        );
        for id in [
            slots.mute,
            slots.volume,
            slots.time,
            Some(trailing.stable_id()),
        ] {
            assert_close(
                center_y(id.unwrap()),
                center_y(slots.play.unwrap()),
                "one row",
            );
        }
        assert!(matches!(
            world.widget_visual_as::<crate::RangeVisual>(slots.volume.unwrap()),
            Some(crate::RangeVisual {
                rail: Some(MINI_VOLUME_GIRTH),
                ..
            })
        ));
    }

    #[test]
    fn mini_shows_a_live_meter_on_its_rail() {
        let mut stage = Stage::new(document(), MediaTransportBar::new().mini().live(true));
        stage.layout(document());
        let slots = stage.slots();
        assert!(stage.hidden(slots.seek.unwrap()));
        assert!(!stage.hidden(slots.live_progress.unwrap()));
        let meter = stage.frame(slots.live_progress.unwrap());
        let strip = stage.frame(slots.strip.unwrap());
        assert_close(
            meter.y + meter.height / 2.0,
            strip.y + strip.height / 2.0,
            "the meter sits on the rail",
        );
        assert_close(meter.width, strip.width, "across the bar");
    }

    #[test]
    fn mini_mute_asks_for_the_opposite_state_and_names_the_press() {
        let mut cx = AppContext::new();
        let bar = cx
            .create_component(document(), MediaTransportBar::new().mini())
            .unwrap();
        MediaTransportBar::assemble(&mut cx, bar).unwrap();
        let mute = cx.read(bar, |bar| bar.mute_button()).unwrap().unwrap();
        let seen = StdArc::new(Mutex::new(Vec::new()));
        let out = StdArc::clone(&seen);
        cx.on(bar, move |_, event: &MediaTransportEvent, _| {
            out.lock().unwrap().push(*event);
        })
        .unwrap();
        let label = |cx: &AppContext| cx.read(mute, |button| button.label.clone()).unwrap();
        assert_eq!(&*label(&cx), "静音");
        cx.activate_icon_button(mute).unwrap();
        cx.update_component(bar, |bar, _| bar.muted = true).unwrap();
        assert_eq!(&*label(&cx), "取消静音");
        cx.activate_icon_button(mute).unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                MediaTransportEvent::Mute(true),
                MediaTransportEvent::Mute(false)
            ]
        );
    }

    #[test]
    fn leaving_mini_puts_every_control_back_where_assembly_made_it() {
        let mut stage = Stage::new(
            document(),
            MediaTransportBar::new().density(MediaTransportDensity::Compact),
        );
        let slots = stage.slots();
        let children = |cx: &AppContext, id: Option<StableNodeId>| {
            cx.world().node(id.unwrap()).unwrap().children.clone()
        };
        let parent = |cx: &AppContext, id: Option<StableNodeId>| {
            cx.world().node(id.unwrap()).unwrap().parent
        };
        let center = children(&stage.cx, slots.center);
        let right = children(&stage.cx, parent(&stage.cx, slots.trailing));
        let left = children(&stage.cx, parent(&stage.cx, slots.leading));
        for density in [MediaTransportDensity::Mini, MediaTransportDensity::Compact] {
            stage
                .cx
                .update_component(stage.bar, |bar, _| bar.density = density)
                .unwrap();
        }
        assert_eq!(children(&stage.cx, slots.center), center);
        assert_eq!(
            children(&stage.cx, parent(&stage.cx, slots.trailing)),
            right
        );
        assert_eq!(children(&stage.cx, parent(&stage.cx, slots.leading)), left);
        assert_eq!(parent(&stage.cx, slots.volume), slots.volume_menu);
        assert!(children(&stage.cx, slots.strip).is_empty());
        for range in [slots.seek, slots.volume] {
            let range = Entity::<RangeField>::from_stable_id(range.unwrap());
            assert_eq!(stage.cx.read(range, |range| range.rail).unwrap(), None);
        }
        stage.layout(document());
        compact_layout_holds(&stage);
    }

    /// The compact row as `compact_is_one_row_...` checks it.
    fn compact_layout_holds(stage: &Stage) {
        let slots = stage.slots();
        let time = stage.frame(slots.time.unwrap());
        let seek = stage.frame(slots.seek.unwrap());
        assert!(time.x + time.width <= seek.x);
        assert_close(
            time.y + time.height / 2.0,
            seek.y + seek.height / 2.0,
            "readout and range share one row",
        );
        assert!(stage.hidden(slots.strip.unwrap()));
        assert!(stage.hidden(slots.mute.unwrap()));
        assert!(!stage.hidden(slots.volume_group.unwrap()));
    }

    #[test]
    fn stacked_puts_the_progress_on_its_own_line_above_the_controls() {
        let stage = Stage::new(
            document(),
            MediaTransportBar::new().density(MediaTransportDensity::Stacked),
        );
        let slots = stage.slots();
        let seek = stage.frame(slots.seek.unwrap());
        let time = stage.frame(slots.time.unwrap());
        let play = stage.frame(slots.play.unwrap());
        let volume = stage.frame(slots.volume_menu.unwrap());
        let row = stage.frame(slots.row.unwrap());
        assert!(
            seek.y + seek.height <= play.y,
            "the range sits above the buttons: seek={seek:?} play={play:?}"
        );
        assert!(time.x + time.width <= seek.x, "readout beside the range");
        let duration = stage.frame(slots.time_duration.unwrap());
        assert!(
            seek.x + seek.width <= duration.x,
            "total time follows the range"
        );
        assert!(!stage.hidden(slots.time_duration.unwrap()));
        assert!(
            seek.width > row.width * 0.6,
            "the range gets most of the line: seek={seek:?} row={row:?}"
        );
        assert!(
            volume.x > row.x + row.width / 2.0,
            "the trailing group stays at the end of the button line"
        );
        assert!(stage.hidden(slots.settings_group.unwrap()));
        assert!(stage.hidden(slots.fullscreen.unwrap()));
    }

    #[test]
    fn a_stacked_inline_bar_is_as_tall_as_its_two_lines() {
        // 进度行靠 `order` 排到按钮前面;量高时也得按这个顺序折行,否则按文档
        // 顺序会折成三行,条下面空出一整行。
        let stage = Stage::new(
            document(),
            MediaTransportBar::new()
                .density(MediaTransportDensity::Stacked)
                .placement(MediaTransportPlacement::Inline),
        );
        let slots = stage.slots();
        let bar = stage.frame(stage.bar.stable_id());
        let play = stage.frame(slots.play.unwrap());
        assert_close(
            bar.y + bar.height,
            play.y + play.height + space::SM,
            "the bar ends one padding below the button line",
        );
    }

    #[test]
    fn an_unseekable_program_keeps_its_range_in_place_but_disabled() {
        let mut stage = Stage::new(document(), MediaTransportBar::new());
        let slots = stage.slots();
        let seek = Entity::<RangeField>::from_stable_id(slots.seek.unwrap());
        stage
            .cx
            .update_component(stage.bar, |bar, _| {
                bar.seekable = false;
                bar.duration = 120.0;
            })
            .unwrap();
        MediaTransportBar::sync(&mut stage.cx, stage.bar).unwrap();
        let (disabled, hidden) = stage
            .cx
            .read(seek, |range| (range.disabled, range.style.layout.hidden))
            .unwrap();
        assert!(disabled && !hidden);
        stage
            .cx
            .update_component(stage.bar, |bar, _| bar.seekable = true)
            .unwrap();
        MediaTransportBar::sync(&mut stage.cx, stage.bar).unwrap();
        assert!(!stage.cx.read(seek, |range| range.disabled).unwrap());
    }

    #[test]
    fn seek_markers_reach_the_progress_range_and_not_the_volume_range() {
        let document = document();
        let mut stage = Stage::new(document, MediaTransportBar::new());
        let slots = stage.slots();
        let seek = Entity::<RangeField>::from_stable_id(slots.seek.unwrap());
        let volume = Entity::<RangeField>::from_stable_id(slots.volume.unwrap());
        let markers: Arc<[RangeMarker]> = Arc::from([RangeMarker::new(40.0, "章节")]);
        stage
            .cx
            .update_component(stage.bar, |bar, _| {
                bar.duration = 100.0;
                bar.position = 10.0;
                bar.markers = Arc::clone(&markers);
            })
            .unwrap();
        MediaTransportBar::sync(&mut stage.cx, stage.bar).unwrap();
        assert_eq!(
            stage.cx.read(seek, |range| range.markers.clone()).unwrap(),
            markers
        );
        assert!(
            stage
                .cx
                .read(volume, |range| range.markers.is_empty())
                .unwrap()
        );
        let track = RangeField::geometry(stage.cx.world(), seek.stable_id())
            .expect("seek geometry")
            .track;
        RangeField::begin_drag(
            &mut stage.cx,
            document,
            3,
            seek.stable_id(),
            track.x + track.width * 0.5,
        )
        .unwrap();
        let preview = stage.cx.read(seek, |range| range.value).unwrap();
        MediaTransportBar::sync(&mut stage.cx, stage.bar).unwrap();
        assert_eq!(
            stage.cx.read(seek, |range| range.value).unwrap(),
            preview,
            "a tick with the same markers leaves the drag preview in place"
        );
        assert_eq!(
            stage.cx.read(seek, |range| range.markers.clone()).unwrap(),
            markers
        );
    }

    #[test]
    fn the_seek_range_is_named_for_assistive_technology_but_draws_no_label() {
        let stage = Stage::new(document(), MediaTransportBar::new());
        let seek = stage.slots().seek.unwrap();
        let world = stage.cx.world();
        assert!(matches!(
            world.widget_visual_as::<crate::RangeVisual>(seek),
            Some(crate::RangeVisual { label: None, .. })
        ));
        let accessible = world
            .project_accessibility(stage.cx.world().node(seek).unwrap().document)
            .into_iter()
            .find(|node| node.id == seek)
            .and_then(|node| node.label);
        assert_eq!(accessible.as_deref(), Some("进度"));
    }

    #[test]
    fn compact_slots_and_explicit_controls_stay_available() {
        let mut stage = Stage::new(
            document(),
            MediaTransportBar::new()
                .density(MediaTransportDensity::Compact)
                .show_fullscreen(true),
        );
        let slots = stage.slots();
        assert!(!stage.hidden(slots.fullscreen.unwrap()));
        assert!(stage.hidden(slots.settings_group.unwrap()));

        let next = stage
            .cx
            .create_detached_component(document(), IconButton::new(Icons::MonitorPlay, "下一个"))
            .unwrap();
        let trailing = stage
            .cx
            .read(stage.bar, |bar| bar.trailing())
            .unwrap()
            .unwrap();
        stage.cx.append_child(trailing, next).unwrap();
        MediaTransportBar::sync(&mut stage.cx, stage.bar).unwrap();
        stage.layout(document());
        let next = stage.frame(next.stable_id());
        let row = stage.frame(slots.row.unwrap());
        assert!(next.width > 0.0 && next.y >= row.y && next.y + next.height <= row.y + row.height);
    }

    #[test]
    fn density_and_placement_changes_apply_on_sync() {
        let mut stage = Stage::new(document(), MediaTransportBar::new());
        let slots = stage.slots();
        let settings = cx_settings(&stage);
        assert!(stage.cx.toggle_action_menu(settings).unwrap());
        assert!(
            stage
                .cx
                .focus_node(document(), slots.fullscreen.unwrap())
                .unwrap()
        );
        let regular = stage.frame(slots.chrome.unwrap()).height;

        stage
            .cx
            .update_component(stage.bar, |bar, _| {
                bar.density = MediaTransportDensity::Compact;
                bar.placement = MediaTransportPlacement::Inline;
            })
            .unwrap();
        MediaTransportBar::sync(&mut stage.cx, stage.bar).unwrap();
        stage.layout(document());
        assert!(stage.frame(slots.chrome.unwrap()).height < regular);
        assert_close(
            stage.frame(stage.bar.stable_id()).y,
            SIBLING_HEIGHT,
            "now inline",
        );
        assert!(stage.hidden(slots.settings_group.unwrap()));
        assert!(
            !stage.cx.read(settings, |menu| menu.popover.open).unwrap(),
            "hiding the settings menu closes it"
        );
        assert_eq!(
            stage.cx.world().focused(document()),
            None,
            "hiding the focused fullscreen button releases focus"
        );

        stage
            .cx
            .update_component(stage.bar, |bar, _| {
                bar.density = MediaTransportDensity::Regular;
                bar.placement = MediaTransportPlacement::Overlay;
            })
            .unwrap();
        MediaTransportBar::sync(&mut stage.cx, stage.bar).unwrap();
        stage.layout(document());
        assert_close(
            stage.frame(slots.chrome.unwrap()).height,
            regular,
            "back to regular",
        );
        assert!(!stage.hidden(slots.settings_group.unwrap()));

        let generation = stage.cx.world().generation();
        MediaTransportBar::sync(&mut stage.cx, stage.bar).unwrap();
        assert_eq!(
            stage.cx.world().generation(),
            generation,
            "an unchanged sync writes nothing"
        );
    }

    fn cx_settings(stage: &Stage) -> Entity<ActionMenu> {
        stage
            .cx
            .read(stage.bar, |bar| bar.settings())
            .unwrap()
            .unwrap()
    }

    #[test]
    fn a_seek_drag_previews_the_readout_and_seeks_once_on_release() {
        let mut stage = Stage::new(
            document(),
            MediaTransportBar::new().density(MediaTransportDensity::Compact),
        );
        let (bar, slots) = (stage.bar, stage.slots());
        sync_time(&mut stage.cx, bar, 10.0, 100.0);
        stage.layout(document());
        let seen = StdArc::new(Mutex::new(Vec::new()));
        let out = StdArc::clone(&seen);
        stage
            .cx
            .on(bar, move |_, event: &MediaTransportEvent, _| {
                out.lock().unwrap().push(*event);
            })
            .unwrap();
        let seek = slots.seek.unwrap();
        let track = RangeField::geometry(stage.cx.world(), seek)
            .expect("seek range geometry")
            .track;
        let at = |fraction: f32| track.x + track.width * fraction;

        RangeField::begin_drag(&mut stage.cx, document(), 1, seek, at(0.3)).unwrap();
        RangeField::update_drag(&mut stage.cx, document(), 1, at(0.6)).unwrap();
        assert_eq!(
            readout(&stage.cx, &slots),
            "1:00 / 1:40",
            "a paused host sends no tick, yet the drag previews the readout"
        );
        sync_time(&mut stage.cx, bar, 11.0, 100.0);
        assert_eq!(readout(&stage.cx, &slots), "1:00 / 1:40");
        assert_eq!(seek_value(&stage.cx, &slots), 60.0);
        assert_eq!(
            *seen.lock().unwrap(),
            vec![MediaTransportEvent::SeekStarted],
            "the drag began; no Seek while it is in flight"
        );

        RangeField::end_drag(&mut stage.cx, document(), 1, false).unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                MediaTransportEvent::SeekStarted,
                MediaTransportEvent::Seek(60.0),
                MediaTransportEvent::SeekEnded,
            ]
        );
        assert_eq!(
            seek_value(&stage.cx, &slots),
            60.0,
            "the committed target holds until the host reports a position"
        );

        seen.lock().unwrap().clear();
        RangeField::begin_drag(&mut stage.cx, document(), 2, seek, at(0.9)).unwrap();
        RangeField::end_drag(&mut stage.cx, document(), 2, true).unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                MediaTransportEvent::SeekStarted,
                MediaTransportEvent::SeekEnded
            ],
            "a cancelled drag never seeks, and still ends"
        );
    }

    #[test]
    fn a_bar_bound_to_a_resource_shows_its_media_time_and_keeps_no_playhead() {
        use crate::Video;
        use nana_ui_runtime::MediaTimeMapping;
        use std::time::Duration;

        let mut stage = Stage::new(
            document(),
            MediaTransportBar::new().density(MediaTransportDensity::Compact),
        );
        let mapping = MediaTimeMapping::new(Duration::ZERO, 10.0);
        let video = stage
            .cx
            .create_detached_component(document(), Video::new("video:9").media_time(Some(mapping)))
            .unwrap();
        stage.cx.append_child(stage.sibling, video).unwrap();
        let (bar, slots) = (stage.bar, stage.slots());
        stage
            .cx
            .update_component(bar, |bar, _| {
                bar.source = Some(video.stable_id());
                bar.duration = 100.0;
            })
            .unwrap();
        MediaTransportBar::sync(&mut stage.cx, bar).unwrap();
        stage.layout(document());
        assert_eq!(readout(&stage.cx, &slots), "0:10 / 1:40");

        // The document's time moves the bar; nobody writes its position.
        stage.cx.advance_animations(Duration::from_secs(5));
        assert_eq!(readout(&stage.cx, &slots), "0:15 / 1:40");
        assert_eq!(seek_value(&stage.cx, &slots), 15.0);
        assert_eq!(stage.cx.read(bar, |bar| bar.position).unwrap(), 0.0);

        let seen = StdArc::new(Mutex::new(Vec::new()));
        let out = StdArc::clone(&seen);
        stage
            .cx
            .on(bar, move |_, event: &MediaTransportEvent, _| {
                out.lock().unwrap().push(*event);
            })
            .unwrap();
        let seek = slots.seek.unwrap();
        stage.layout(document());
        let track = RangeField::geometry(stage.cx.world(), seek)
            .expect("seek range geometry")
            .track;
        let at = |fraction: f32| track.x + track.width * fraction;
        RangeField::begin_drag(&mut stage.cx, document(), 1, seek, at(0.3)).unwrap();
        RangeField::update_drag(&mut stage.cx, document(), 1, at(0.6)).unwrap();
        assert_eq!(readout(&stage.cx, &slots), "1:00 / 1:40");
        let world_now = stage.cx.world().animation_now();
        // A frame and a host write during the drag: the preview stays on the
        // bar's readout, the clock and the mapping stay where they were, and
        // the preview never becomes the bar's position.
        stage.cx.advance_animations(Duration::from_secs(6));
        stage
            .cx
            .update_component(bar, |bar, _| bar.playing = true)
            .unwrap();
        assert_eq!(readout(&stage.cx, &slots), "1:00 / 1:40");
        assert_eq!(stage.cx.read(bar, |bar| bar.position).unwrap(), 0.0);
        assert_eq!(
            stage.cx.world().media_time_mapping(video.stable_id()),
            Some(&mapping)
        );
        assert_eq!(
            stage.cx.world().animation_now(),
            world_now + Duration::from_secs(1),
            "only the frame moved the clock"
        );

        RangeField::end_drag(&mut stage.cx, document(), 1, false).unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                MediaTransportEvent::SeekStarted,
                MediaTransportEvent::Seek(60.0),
                MediaTransportEvent::SeekEnded,
            ]
        );
        assert_eq!(stage.cx.read(bar, |bar| bar.position).unwrap(), 0.0);
        assert_eq!(
            stage.cx.world().media_time_mapping(video.stable_id()),
            Some(&mapping),
            "the bar does not seek the resource itself"
        );

        // The application commits the seek to the mapping.
        let now = stage.cx.world().animation_now();
        stage
            .cx
            .update_component(video, |video, _| {
                video.media_time = Some(mapping.seeked(now, 60.0));
            })
            .unwrap();
        stage.cx.advance_animations(Duration::from_secs(7));
        assert_eq!(readout(&stage.cx, &slots), "1:01 / 1:40");
        assert_eq!(seek_value(&stage.cx, &slots), 61.0);
    }

    #[test]
    fn two_documents_in_one_context_each_drive_their_own_chrome() {
        let mut cx = AppContext::new();
        let documents = [document(), DocumentId::new(2).unwrap()];
        let bars = documents.map(|document| {
            let bar = cx
                .create_component(
                    document,
                    MediaTransportBar::new().density(MediaTransportDensity::Compact),
                )
                .unwrap();
            assert!(MediaTransportBar::assemble(&mut cx, bar).unwrap());
            bar
        });
        let seen = StdArc::new(Mutex::new(Vec::new()));
        for (index, bar) in bars.into_iter().enumerate() {
            let out = StdArc::clone(&seen);
            cx.on(bar, move |_, event: &MediaTransportEvent, _| {
                out.lock().unwrap().push((index, *event));
            })
            .unwrap();
        }
        for (bar, document) in bars.into_iter().zip(documents) {
            let slots = cx.read(bar, |bar| bar.slots().clone()).unwrap();
            for id in [
                slots.play,
                slots.time,
                slots.seek,
                slots.volume_menu,
                slots.settings,
                slots.fullscreen,
                slots.leading,
                slots.trailing,
                slots.secondary,
            ] {
                let id = id.expect("every built-in control is assembled");
                assert_eq!(cx.world().node(id).unwrap().document, document);
            }
        }
        sync_time(&mut cx, bars[1], 30.0, 60.0);
        let second = cx.read(bars[1], |bar| bar.slots().clone()).unwrap();
        let first = cx.read(bars[0], |bar| bar.slots().clone()).unwrap();
        assert_eq!(readout(&cx, &second), "0:30 / 1:00");
        assert_eq!(readout(&cx, &first), "0:00 / 0:00");
        cx.activate_icon_button(Entity::from_stable_id(second.play.unwrap()))
            .unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            vec![(1, MediaTransportEvent::PlayPause)]
        );
    }

    #[test]
    fn a_compact_inline_bar_shares_a_row_with_host_content() {
        let mut cx = AppContext::new();
        let strip = cx
            .create_component(
                document(),
                Stack::row(0.0).with_layout(|layout| {
                    layout.width = Some(LengthSpec::Px(STAGE_WIDTH));
                    layout.height = Some(LengthSpec::Px(112.0));
                    layout.align_items = AlignSpec::Center;
                }),
            )
            .unwrap();
        let cover = cx
            .create_detached_component(
                document(),
                Stack::row(0.0).with_layout(|layout| {
                    layout.width = Some(LengthSpec::Px(120.0));
                    layout.height = Some(LengthSpec::Px(68.0));
                    layout.flex_shrink = Some(0.0);
                }),
            )
            .unwrap();
        cx.append_child(strip, cover).unwrap();
        let mut bar = MediaTransportBar::new()
            .density(MediaTransportDensity::Compact)
            .placement(MediaTransportPlacement::Inline);
        Arc::make_mut(&mut bar.style.layout).flex_grow = Some(1.0);
        let bar = cx.create_detached_component(document(), bar).unwrap();
        cx.append_child(strip, bar).unwrap();
        MediaTransportBar::assemble(&mut cx, bar).unwrap();
        cx.layout_document(
            document(),
            nana_ui_runtime::LayoutViewport::new(STAGE_WIDTH, STAGE_HEIGHT),
        )
        .unwrap();
        let bar =
            nana_ui_runtime::__framework::world_component_layout_box(cx.world(), bar.stable_id())
                .unwrap();
        assert_close(bar.x, 120.0, "the bar starts after the host cover");
        assert_close(
            bar.x + bar.width,
            STAGE_WIDTH,
            "and takes the rest of the row",
        );
        assert!(bar.y > 0.0 && bar.y + bar.height < 112.0, "{bar:?}");
    }

    #[test]
    fn readout_comparison_matches_the_formatted_text() {
        assert!(reads_time("1:05 / 1:00:00", 65.2, 3600.0));
        assert!(!reads_time("1:05 / 1:00:0", 65.2, 3600.0));
        assert!(!reads_time("1:05 / 1:00:000", 65.2, 3600.0));
        assert!(!reads_time("", 0.0, 0.0));
        assert!(reads_time(&time_readout(f64::NAN, 59.9), f64::NAN, 59.9));
    }

    #[test]
    fn media_clock_formats_minutes_and_hours() {
        assert_eq!(media_clock(0.0), "0:00");
        assert_eq!(media_clock(65.9), "1:05");
        assert_eq!(media_clock(3725.0), "1:02:05");
        assert_eq!(media_clock(-3.0), "0:00");
        assert_eq!(media_clock(f64::NAN), "0:00");
    }

    /// The application hides the bar while playback is unavailable
    /// (`.visible(..)`) and the idle policy hides it after a while: neither
    /// undoes the other. A binding re-run (a playback tick) keeps an idle
    /// bar hidden, reveal does not show a bar the application hid, and the
    /// bar shows again once both allow it.
    #[test]
    fn availability_and_idle_hide_the_bar_together() {
        use nana_ui_runtime::view::{signal, widget};
        use std::time::{Duration, Instant};
        let mut cx = AppContext::new();
        let parent = cx.create_component(document(), Stack::column(0.0)).unwrap();
        let state = std::cell::Cell::new(None);
        let refs = std::cell::Cell::new(None);
        cx.mount_view(parent.stable_id(), || {
            let (available, position) = (signal(true), signal(0.0f64));
            let bar = nana_ui_runtime::view::entity_ref::<MediaTransportBar>();
            state.set(Some((available, position)));
            refs.set(Some(bar));
            widget(MediaTransportBar::new())
                .entity_ref(bar)
                .visible(available)
                .bind(move |bar| bar.position = position.get())
        })
        .unwrap();
        let (available, position) = state.get().unwrap();
        let bar = refs.get().unwrap().get().unwrap();
        let hidden = |cx: &AppContext| {
            cx.world()
                .node_style(bar.stable_id())
                .unwrap()
                .layout
                .hidden
        };
        let now = Instant::now();
        MediaTransportBar::sync_overlay_visibility(&mut cx, bar, now, true).unwrap();
        MediaTransportBar::sync_overlay_visibility(
            &mut cx,
            bar,
            now + nana_ui_runtime::OVERLAY_IDLE,
            true,
        )
        .unwrap();
        assert!(hidden(&cx), "idle");

        position.set(12.0);
        cx.flush_reactive().unwrap();
        assert_eq!(cx.read(bar, |bar| bar.position).unwrap(), 12.0);
        assert!(hidden(&cx), "a playback tick keeps the idle bar hidden");

        available.set(false);
        cx.flush_reactive().unwrap();
        MediaTransportBar::reveal_overlay(&mut cx, bar, now + Duration::from_secs(5)).unwrap();
        assert!(
            hidden(&cx),
            "reveal does not show a bar the application hid"
        );
        assert!(!cx.read(bar, MediaTransportBar::shown).unwrap());

        available.set(true);
        cx.flush_reactive().unwrap();
        assert!(!hidden(&cx), "available again, and revealed");
        assert!(cx.read(bar, MediaTransportBar::shown).unwrap());
    }

    /// The bar reports its own menus opening and closing, however they
    /// close, so a host re-syncs the idle hide without listening on nodes
    /// the bar built; after the close the sync restarts the idle timer.
    #[test]
    fn the_bar_reports_its_menus_opening_and_closing() {
        use std::time::Instant;
        let mut cx = AppContext::new();
        let bar = cx
            .create_component(document(), MediaTransportBar::new())
            .unwrap();
        MediaTransportBar::assemble(&mut cx, bar).unwrap();
        let events = StdArc::new(Mutex::new(Vec::new()));
        let seen = StdArc::clone(&events);
        cx.on(bar, move |_, event: &MediaTransportEvent, _| {
            seen.lock().unwrap().push(*event);
        })
        .unwrap();
        let take = || std::mem::take(&mut *events.lock().unwrap());
        let (settings, volume) = cx
            .read(bar, |bar| {
                (bar.settings().unwrap(), bar.volume_menu().unwrap())
            })
            .unwrap();

        cx.toggle_action_menu(settings).unwrap();
        assert_eq!(take(), [MediaTransportEvent::MenuOpened]);
        let now = Instant::now();
        assert_eq!(
            MediaTransportBar::sync_overlay_visibility(&mut cx, bar, now, true).unwrap(),
            None
        );
        assert!(cx.dismiss_popovers_on_escape().unwrap());
        assert_eq!(take(), [MediaTransportEvent::MenuClosed]);
        assert_eq!(
            MediaTransportBar::sync_overlay_visibility(&mut cx, bar, now, true).unwrap(),
            Some(now + nana_ui_runtime::OVERLAY_IDLE),
            "the close restarts the idle timer"
        );

        cx.toggle_popover(volume).unwrap();
        assert_eq!(take(), [MediaTransportEvent::MenuOpened]);
        assert!(cx.dismiss_popovers_outside(None).unwrap());
        assert_eq!(take(), [MediaTransportEvent::MenuClosed]);

        cx.toggle_action_menu(settings).unwrap();
        take();
        cx.update_component(bar, |bar, _| bar.show_settings = Some(false))
            .unwrap();
        assert_eq!(
            take(),
            [MediaTransportEvent::MenuClosed],
            "hiding the open settings menu closes it"
        );
    }

    /// A live room that is not ready hides the play button, as a view binds
    /// it; the focus does not stay on a hidden button, and the button comes
    /// back when the room is ready.
    #[test]
    fn show_play_hides_the_play_button() {
        use nana_ui_runtime::view::{signal, widget};
        let mut cx = AppContext::new();
        let parent = cx.create_component(document(), Stack::column(0.0)).unwrap();
        let state = std::cell::Cell::new(None);
        let refs = std::cell::Cell::new(None);
        cx.mount_view(parent.stable_id(), || {
            let ready = signal(true);
            let bar = nana_ui_runtime::view::entity_ref::<MediaTransportBar>();
            state.set(Some(ready));
            refs.set(Some(bar));
            widget(MediaTransportBar::new().live(true))
                .entity_ref(bar)
                .bind(move |bar| bar.show_play = Some(ready.get()))
        })
        .unwrap();
        let ready = state.get().unwrap();
        let bar = refs.get().unwrap().get().unwrap();
        let play = cx.read(bar, |bar| bar.play().unwrap()).unwrap();
        let hidden = |cx: &AppContext| {
            cx.world()
                .node_style(play.stable_id())
                .unwrap()
                .layout
                .hidden
        };
        assert!(!hidden(&cx));
        assert!(cx.focus_node(document(), play.stable_id()).unwrap());

        ready.set(false);
        cx.flush_reactive().unwrap();
        assert!(hidden(&cx), "not ready: no play button");
        assert_eq!(
            cx.world().focused(document()),
            None,
            "the focus leaves the hidden button"
        );

        ready.set(true);
        cx.flush_reactive().unwrap();
        assert!(!hidden(&cx));
    }
    #[test]
    fn assemble_is_idempotent() {
        let mut cx = AppContext::new();
        let bar = cx
            .create_component(document(), MediaTransportBar::new())
            .unwrap();
        assert!(MediaTransportBar::assemble(&mut cx, bar).unwrap());
        let first = cx.read(bar, |bar| bar.slots().clone()).unwrap();
        assert!(!MediaTransportBar::assemble(&mut cx, bar).unwrap());
        let second = cx.read(bar, |bar| bar.slots().clone()).unwrap();
        assert_eq!(first, second);
    }
}
