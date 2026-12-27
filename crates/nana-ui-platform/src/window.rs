use std::sync::{Arc, Mutex, OnceLock};

/// Stable application-owned window identity. Platform backends keep their
/// native/winit window IDs private and map them to this value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowId(pub u64);

impl WindowId {
    pub const PRIMARY: Self = Self(0);
}

/// Logical inset reserved for window-management controls (macOS traffic lights
/// on the leading edge, Windows/Linux client caption buttons on the trailing
/// edge) in logical points.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WindowChromeControlsInset {
    /// Reserved width on the leading (left) edge in logical points.
    pub leading: f32,
    /// Reserved width on the trailing (right) edge in logical points.
    pub trailing: f32,
    /// Reserved height of the controls band from the top edge in logical points.
    pub top: f32,
}

impl WindowChromeControlsInset {
    pub const ZERO: Self = Self {
        leading: 0.0,
        trailing: 0.0,
        top: 0.0,
    };

    /// Scale this inset from display logical points into content logical
    /// points under `content_zoom` (dividing by [`valid_content_zoom`]).
    pub fn scaled(self, content_zoom: f32) -> Self {
        let zoom = valid_content_zoom(content_zoom);
        if zoom == 1.0 {
            return self;
        }
        Self {
            leading: self.leading / zoom,
            trailing: self.trailing / zoom,
            top: self.top / zoom,
        }
    }

    pub const fn is_empty(self) -> bool {
        self.leading <= 0.0 && self.trailing <= 0.0
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WindowGeometry {
    pub physical_position: Option<(i32, i32)>,
    pub physical_size: (u32, u32),
    pub logical_position: Option<(f32, f32)>,
    pub logical_size: (f32, f32),
    pub scale_factor: f32,
    pub maximized: bool,
    /// Logical area reserved for native or platform window-management controls
    /// (macOS traffic lights, Windows/Linux caption buttons) in display logical
    /// points; scaled into content coordinates by [`Self::content`].
    pub chrome_controls_inset: WindowChromeControlsInset,
}

/// The content zoom a window accepts; see [`WindowCommand::SetContentZoom`].
pub const CONTENT_ZOOM_RANGE: std::ops::RangeInclusive<f32> = 0.25..=5.0;

/// `zoom` clamped into [`CONTENT_ZOOM_RANGE`]; `1.0` when it is not a finite
/// positive number.
pub fn valid_content_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() && zoom > 0.0 {
        zoom.clamp(*CONTENT_ZOOM_RANGE.start(), *CONTENT_ZOOM_RANGE.end())
    } else {
        1.0
    }
}

impl WindowGeometry {
    /// The geometry the window's content lives in under content `zoom`: the
    /// same physical surface, a scale factor `zoom` times the display's, and
    /// a logical size `zoom` times smaller. Layout, painting, hit testing,
    /// accessibility bounds and the IME caret all use it, so every logical
    /// unit — fixed widths, borders, icons, text — grows by `zoom` together.
    ///
    /// The window itself does not change: physical size, desktop position
    /// and maximized state are the window's, and window sizes (minimum
    /// size, `SetBounds`, persisted geometry) stay in the display's logical
    /// units. `zoom` is passed through [`valid_content_zoom`].
    pub fn content(self, zoom: f32) -> Self {
        let zoom = valid_content_zoom(zoom);
        if zoom == 1.0 {
            return self;
        }
        Self {
            logical_size: (self.logical_size.0 / zoom, self.logical_size.1 / zoom),
            scale_factor: self.scale_factor * zoom,
            chrome_controls_inset: self.chrome_controls_inset.scaled(zoom),
            ..self
        }
    }

    /// Logical area reserved for window-management controls (macOS traffic
    /// lights on the leading edge, Windows/Linux caption buttons on the
    /// trailing edge). Under [`Self::content`], the inset is scaled into
    /// content logical coordinates.
    pub const fn chrome_controls_inset(self) -> WindowChromeControlsInset {
        self.chrome_controls_inset
    }

    /// Convert a global logical screen point (the space of
    /// [`PointerInput::screen_x`](crate::PointerInput::screen_x) and
    /// [`Self::logical_position`]) into this window's content logical
    /// coordinates under `content_zoom`.
    ///
    /// `reference_scale` is the desktop reference scale used to map physical
    /// pixels to global logical space on platforms with a single pixel grid
    /// (the primary monitor's scale on Windows/Linux); when `None` (or on
    /// macOS, where each display uses its own logical scale), this window's
    /// `scale_factor` is used.
    ///
    /// Returns `None` when `logical_position` is unavailable, any input is
    /// non-finite, or the point lies outside this window's content bounds.
    pub fn screen_to_content_point(
        self,
        screen_position: [f32; 2],
        content_zoom: f32,
        reference_scale: Option<f32>,
    ) -> Option<[f32; 2]> {
        self.screen_to_content_point_for(
            screen_position,
            content_zoom,
            reference_scale,
            cfg!(target_os = "macos"),
        )
    }

    /// Convert a point in this window's content logical coordinates under
    /// `content_zoom` into the global logical screen space of
    /// [`PointerInput::screen_x`](crate::PointerInput::screen_x).
    pub fn content_to_screen_point(
        self,
        content_position: [f32; 2],
        content_zoom: f32,
        reference_scale: Option<f32>,
    ) -> Option<[f32; 2]> {
        self.content_to_screen_point_for(
            content_position,
            content_zoom,
            reference_scale,
            cfg!(target_os = "macos"),
        )
    }

    fn client_to_screen_ratio(
        self,
        content_zoom: f32,
        reference_scale: Option<f32>,
        per_display_logical_origin: bool,
    ) -> f32 {
        let own_scale = if self.scale_factor.is_finite() && self.scale_factor > 0.0 {
            self.scale_factor
        } else {
            1.0
        };
        let desktop_scale = if per_display_logical_origin {
            own_scale
        } else {
            reference_scale
                .filter(|scale| scale.is_finite() && *scale > 0.0)
                .unwrap_or(own_scale)
        };
        let zoom = valid_content_zoom(content_zoom);
        ((own_scale / desktop_scale) * zoom).max(1e-4)
    }

    fn screen_to_content_point_for(
        self,
        screen_position: [f32; 2],
        content_zoom: f32,
        reference_scale: Option<f32>,
        per_display_logical_origin: bool,
    ) -> Option<[f32; 2]> {
        let (lx, ly) = self.logical_position?;
        if !screen_position[0].is_finite()
            || !screen_position[1].is_finite()
            || !lx.is_finite()
            || !ly.is_finite()
        {
            return None;
        }
        let ratio =
            self.client_to_screen_ratio(content_zoom, reference_scale, per_display_logical_origin);
        let x = (screen_position[0] - lx) / ratio;
        let y = (screen_position[1] - ly) / ratio;
        let content = self.content(content_zoom);
        (x >= 0.0 && y >= 0.0 && x <= content.logical_size.0 && y <= content.logical_size.1)
            .then_some([x, y])
    }

    fn content_to_screen_point_for(
        self,
        content_position: [f32; 2],
        content_zoom: f32,
        reference_scale: Option<f32>,
        per_display_logical_origin: bool,
    ) -> Option<[f32; 2]> {
        let (lx, ly) = self.logical_position?;
        if !content_position[0].is_finite()
            || !content_position[1].is_finite()
            || !lx.is_finite()
            || !ly.is_finite()
        {
            return None;
        }
        let ratio =
            self.client_to_screen_ratio(content_zoom, reference_scale, per_display_logical_origin);
        Some([
            lx + content_position[0] * ratio,
            ly + content_position[1] * ratio,
        ])
    }
}

/// Logical bounds of one display in the global logical coordinate space.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DisplayBounds {
    pub position: (f64, f64),
    pub size: (f64, f64),
}

const MIN_VISIBLE_TOP_BAND: f64 = 36.0;

impl DisplayBounds {
    fn intersects(&self, position: (f64, f64), size: (f64, f64)) -> bool {
        position.0 < self.position.0 + self.size.0
            && position.0 + size.0 > self.position.0
            && position.1 < self.position.1 + self.size.1
            && position.1 + size.1 > self.position.1
    }

    fn horizontal_overlap(&self, x: f64, width: f64) -> f64 {
        ((x + width).min(self.position.0 + self.size.0) - x.max(self.position.0)).max(0.0)
    }

    fn top_band_y_bounds(&self, height: f64) -> (f64, f64) {
        let band = height.clamp(1.0, MIN_VISIBLE_TOP_BAND);
        let min_y = self.position.1;
        let max_y = self.position.1 + (self.size.1 - band).max(0.0);
        (min_y, max_y)
    }

    fn has_reachable_top_band(&self, position: (f64, f64), size: (f64, f64)) -> bool {
        let min_x = size.0.clamp(1.0, MIN_VISIBLE_TOP_BAND);
        let (min_y, max_y) = self.top_band_y_bounds(size.1);
        self.horizontal_overlap(position.0, size.0) >= min_x
            && position.1 >= min_y
            && position.1 <= max_y
    }

    fn vertical_distance_to_top_band(&self, y: f64, height: f64) -> f64 {
        let (min_y, max_y) = self.top_band_y_bounds(height);
        (min_y - y).max(y - max_y).max(0.0)
    }

    fn distance_squared(&self, position: (f64, f64), size: (f64, f64)) -> f64 {
        let dx = (self.position.0 - (position.0 + size.0))
            .max(position.0 - (self.position.0 + self.size.0))
            .max(0.0);
        let dy = (self.position.1 - (position.1 + size.1))
            .max(position.1 - (self.position.1 + self.size.1))
            .max(0.0);
        dx * dx + dy * dy
    }

    pub(crate) fn clamp_position(&self, position: (f64, f64), size: (f64, f64)) -> (f64, f64) {
        let max_x = self.position.0 + (self.size.0 - size.0).max(0.0);
        let max_y = self.position.1 + (self.size.1 - size.1).max(0.0);
        (
            position.0.clamp(self.position.0, max_x),
            position.1.clamp(self.position.1, max_y),
        )
    }
}

/// Keeps a restored window position on-screen with its top title band reachable.
///
/// Positions persisted from a previous session can point at a display that has
/// since been disconnected, or leave the top chrome pushed above the work area.
/// Intentional side overhangs stay put as long as a display holds the top
/// title band; otherwise an intersecting frame is nudged back until its top
/// edge and minimum horizontal grab band sit inside the best-overlapping display,
/// and a completely off-screen frame is clamped into the nearest display. An empty
/// display list also passes the position through.
pub fn clamp_position_to_displays(
    position: (f64, f64),
    size: (f64, f64),
    displays: &[DisplayBounds],
) -> (f64, f64) {
    if displays.is_empty()
        || displays
            .iter()
            .any(|display| display.has_reachable_top_band(position, size))
    {
        return position;
    }
    if let Some(display) = displays
        .iter()
        .filter(|display| display.intersects(position, size))
        .max_by(|a, b| {
            a.horizontal_overlap(position.0, size.0)
                .total_cmp(&b.horizontal_overlap(position.0, size.0))
                .then_with(|| {
                    b.vertical_distance_to_top_band(position.1, size.1)
                        .total_cmp(&a.vertical_distance_to_top_band(position.1, size.1))
                })
        })
    {
        let (min_y, max_y) = display.top_band_y_bounds(size.1);
        let y = position.1.clamp(min_y, max_y);
        let min_x = size.0.clamp(1.0, MIN_VISIBLE_TOP_BAND);
        let x = if display.horizontal_overlap(position.0, size.0) >= min_x {
            position.0
        } else {
            let lo = display.position.0 + min_x - size.0;
            let hi = display.position.0 + display.size.0 - min_x;
            if lo <= hi {
                position.0.clamp(lo, hi)
            } else {
                display.position.0
            }
        };
        return (x, y);
    }
    let Some(nearest) = displays.iter().min_by(|a, b| {
        a.distance_squared(position, size)
            .total_cmp(&b.distance_squared(position, size))
    }) else {
        return position;
    };
    nearest.clamp_position(position, size)
}

/// Index of the display holding `position`, else of the one whose edge is
/// nearest to it; the first such display on a tie.
pub fn display_index_at(position: (f64, f64), displays: &[DisplayBounds]) -> Option<usize> {
    displays
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            a.distance_squared(position, (0.0, 0.0))
                .total_cmp(&b.distance_squared(position, (0.0, 0.0)))
        })
        .map(|(index, _)| index)
}

/// Fits a tool window into one available display, including partially offscreen frames.
pub fn fit_window_to_displays(
    position: (f64, f64),
    size: (f64, f64),
    displays: &[DisplayBounds],
) -> ((f64, f64), (f64, f64)) {
    let center = (position.0 + size.0 / 2.0, position.1 + size.1 / 2.0);
    let Some(display) = display_index_at(center, displays).map(|index| &displays[index]) else {
        return (position, size);
    };
    let size = (
        size.0.min(display.size.0).max(1.0),
        size.1.min(display.size.1).max(1.0),
    );
    (display.clamp_position(position, size), size)
}

#[derive(Debug, Clone, PartialEq)]
pub enum WindowEvent {
    /// Rejected before opening. DuplicateRequest does not finish the active
    /// request with that same identity.
    FileDialogRejected {
        id: WindowId,
        request_id: u64,
        error: nana_ui_core::FileDialogError,
    },
    /// Completion of one accepted window-owned dialog request.
    FileDialogCompleted {
        id: WindowId,
        result: nana_ui_core::FileDialogResult,
    },
    /// Auxiliary creation failed; no window is retained for this id.
    OpenFailed {
        id: WindowId,
        error: String,
    },
    /// Acknowledges the requested hit-testing change, including failures.
    MousePassthroughChanged {
        id: WindowId,
        enabled: bool,
        result: Result<(), String>,
    },
    /// Acknowledges a taskbar-entry request, including failures. `skip_taskbar`
    /// is the effective state: a failed request leaves the previous value.
    SkipTaskbarChanged {
        id: WindowId,
        skip_taskbar: bool,
        result: Result<(), String>,
    },
    Ready {
        id: WindowId,
        geometry: WindowGeometry,
    },
    Resized {
        id: WindowId,
        geometry: WindowGeometry,
    },
    Moved {
        id: WindowId,
        geometry: WindowGeometry,
    },
    VisibilityChanged {
        id: WindowId,
        hidden: bool,
    },
    FocusChanged {
        id: WindowId,
        focused: bool,
    },
    /// The system "reduce motion" preference changed. Sent to every window;
    /// read the current value from `RuntimeProgramContext::reduced_motion`.
    ReducedMotionChanged {
        id: WindowId,
        reduced: bool,
    },
    /// The system high-contrast flag changed. Sent to every window; read the
    /// current value from `RuntimeProgramContext::high_contrast`.
    HighContrastChanged {
        id: WindowId,
        high_contrast: bool,
    },
    /// The system "reduce transparency" preference changed (macOS). Sent to
    /// every window; read the current value from
    /// `RuntimeProgramContext::reduced_transparency`.
    ReducedTransparencyChanged {
        id: WindowId,
        reduced: bool,
    },
    /// The system text-size factor changed (Windows "Text size"). Sent to
    /// every window; read the current value from
    /// `RuntimeProgramContext::text_scale`. NanaUI does not apply it.
    TextScaleChanged {
        id: WindowId,
        scale: f32,
    },
    /// A hovering mouse or pen pointer entered (`inside`) or left the client
    /// area. Delivered only on change. Touch contacts never report presence,
    /// and the leave a host-started native window drag produces is withheld
    /// until the pointer is reported again. Hiding the window reports a leave.
    PointerPresenceChanged {
        id: WindowId,
        inside: bool,
    },
    /// Observed pointer position in content logical coordinates while
    /// [`MousePassthroughMode::Forward`] has native hit-testing passed through
    /// (`position: Some((x, y))` when moving inside the client area, `None`
    /// when leaving the client area, hiding the window, or disabling Forward
    /// passthrough). Delivered only when the observed position changes, so
    /// applications can react to hover without polling `pointer_position`.
    PassthroughPointerObserved {
        id: WindowId,
        position: Option<(f32, f32)>,
    },
    CloseRequested {
        id: WindowId,
    },
    Closed {
        id: WindowId,
    },
    /// The operating system switched between light and dark appearance.
    /// Only delivered on platforms that report it; see [`SystemAppearance`].
    AppearanceChanged {
        id: WindowId,
        appearance: SystemAppearance,
    },
    /// Effective fullscreen state, level and display. Delivered after `Ready`,
    /// after each fullscreen or level request, and when the platform reports a
    /// change — only when it differs from the previous delivery.
    ModeChanged {
        id: WindowId,
        mode: WindowModeState,
    },
    /// Connected display topology changed (hot-plug, unplug, resolution, or
    /// arrangement change). Delivered to open windows when the display snapshot
    /// diverges from the previous observation.
    DisplaysChanged {
        id: WindowId,
        displays: Vec<DisplayInfo>,
    },
    /// Where the host put an anchored popup window, in global logical
    /// coordinates, or why it could not place it (the platform reports no
    /// window positions, or the owner is gone). Delivered after `Ready` and
    /// whenever the solved frame, side or failure changes. A failed placement
    /// leaves the window where the platform put it.
    PopupPlaced {
        id: WindowId,
        result: Result<crate::PopupPlacement, String>,
    },
    /// The host is dismissing an anchored popup under its
    /// [`PopupLightDismiss`](crate::PopupLightDismiss). Delivered before the
    /// window is hidden or closed.
    PopupDismissed {
        id: WindowId,
        reason: crate::PopupDismissReason,
    },
}

/// Session identity of a connected display. Equal across enumerations within
/// one process; only macOS keeps it across reconnects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DisplayId(pub u128);

/// One connected display as enumerated by the window host.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayInfo {
    pub id: DisplayId,
    pub name: Option<String>,
    pub physical_position: Option<(i32, i32)>,
    pub physical_size: Option<(u32, u32)>,
    pub scale_factor: f64,
    pub refresh_rate_millihertz: Option<std::num::NonZeroU32>,
    /// Never reported on Wayland.
    pub primary: bool,
}

impl DisplayInfo {
    /// Bounds in the global logical space of `WindowDescriptor::initial_position`,
    /// where `desktop_scale` converts desktop pixels to that space. The host
    /// uses one scale for every display wherever the desktop is a single pixel
    /// grid, so displays with different scale factors never overlap.
    pub fn logical_bounds(&self, desktop_scale: f64) -> Option<DisplayBounds> {
        let (x, y) = self.physical_position?;
        let (width, height) = self.physical_size?;
        let scale = desktop_scale;
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        Some(DisplayBounds {
            position: (f64::from(x) / scale, f64::from(y) / scale),
            size: (f64::from(width) / scale, f64::from(height) / scale),
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum FullscreenMode {
    /// Borderless fullscreen at the display's current video mode.
    #[default]
    Borderless,
    /// Fullscreen that stays among the other windows: on macOS without a
    /// separate Space; on Windows filling the work area, so the taskbar stays
    /// above and usable; `Borderless` elsewhere.
    Simple,
}

impl FullscreenMode {
    /// Whether entering or leaving this fullscreen mode switches the native
    /// window surface immediately without an asynchronous Space transition.
    ///
    /// On macOS only [`Self::Simple`] switches immediately; native Space
    /// fullscreen ([`Self::Borderless`]) animates across Spaces, during which
    /// changing native surface opacity causes compositor artifacts. On Windows
    /// and Linux both modes switch immediately.
    pub const fn switches_surface_immediately(self) -> bool {
        self.switches_surface_immediately_for(cfg!(target_os = "macos"))
    }

    const fn switches_surface_immediately_for(self, is_macos: bool) -> bool {
        match self {
            Self::Simple => true,
            Self::Borderless => !is_macos,
        }
    }
}

/// Whether a window that dynamically alternates between transparent and opaque
/// backgrounds should switch its native surface to opaque in `fullscreen`.
///
/// On Windows and Linux native opaque surfaces switch cleanly in every mode;
/// on macOS only [`FullscreenMode::Simple`] switches immediately without
/// altering rounded window corners or Space fullscreen animations.
pub const fn prefers_native_opaque_surface(fullscreen: Option<FullscreenMode>) -> bool {
    prefers_native_opaque_surface_for(fullscreen, cfg!(target_os = "macos"))
}

const fn prefers_native_opaque_surface_for(
    fullscreen: Option<FullscreenMode>,
    is_macos: bool,
) -> bool {
    match fullscreen {
        Some(mode) => mode.switches_surface_immediately_for(is_macos),
        None => !is_macos,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct FullscreenRequest {
    pub mode: FullscreenMode,
    /// `None` keeps the window's current display.
    pub display: Option<DisplayId>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum WindowLevel {
    #[default]
    Normal,
    AlwaysOnTop,
    AlwaysOnBottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowModeState {
    /// `Simple` is reported only on macOS.
    pub fullscreen: Option<FullscreenMode>,
    /// The level last applied by the host; platforms do not report level
    /// changes made outside the application.
    pub level: WindowLevel,
    pub display: Option<DisplayId>,
}

/// Operating-system light/dark preference.
///
/// Platforms that do not report a preference yield `None` from
/// `system_appearance` queries and never emit
/// [`WindowEvent::AppearanceChanged`]; consumers keep their stored choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SystemAppearance {
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WindowRole {
    #[default]
    Main,
    Tool,
    /// Glued directly beneath its `parent`: the same client area, moving,
    /// resizing, hiding and changing level with it, never taking input or
    /// activation, and kept drawing while the parent covers it. It is a
    /// separate top-level window with its own title, so screen-capture
    /// software can capture it on its own; one visual window becomes two
    /// native ones. Requires `parent`; the host fills in its geometry, keeps
    /// it out of the taskbar and gives it no shadow, persistence or
    /// accessibility tree. Platforms without one fail to open it.
    Underlay,
}

/// Unpremultiplied 32-bit RGBA window / taskbar / Dock identity image.
///
/// By default the icon is treated as a full-bleed brand mark: when it is
/// applied as the macOS Dock icon it is fitted into the system icon grid
/// automatically. Artwork that already carries platform margins opts out via
/// [`WindowIcon::exact_pixels`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowIcon {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    exact_pixels: bool,
}

impl WindowIcon {
    pub fn from_rgba(rgba: Vec<u8>, width: u32, height: u32) -> Result<Self, WindowIconError> {
        if width == 0 || height == 0 {
            return Err(WindowIconError::Empty);
        }
        if !rgba.len().is_multiple_of(4) {
            return Err(WindowIconError::ByteCountNotDivisibleBy4 {
                byte_count: rgba.len(),
            });
        }
        let pixels = rgba.len() / 4;
        let expected = width as usize * height as usize;
        if pixels != expected {
            return Err(WindowIconError::DimensionsMismatch {
                width,
                height,
                pixel_count: pixels,
            });
        }
        Ok(Self {
            rgba,
            width,
            height,
            exact_pixels: false,
        })
    }

    /// Declare the artwork already follows the platform icon grid, so the
    /// Dock application must use the pixels as-is.
    pub fn exact_pixels(mut self, exact: bool) -> Self {
        self.exact_pixels = exact;
        self
    }

    pub fn uses_exact_pixels(&self) -> bool {
        self.exact_pixels
    }

    pub fn set_exact_pixels(&mut self, exact: bool) {
        self.exact_pixels = exact;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowIconError {
    Empty,
    ByteCountNotDivisibleBy4 {
        byte_count: usize,
    },
    DimensionsMismatch {
        width: u32,
        height: u32,
        pixel_count: usize,
    },
}

impl std::fmt::Display for WindowIconError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "window icon width and height must be non-zero"),
            Self::ByteCountNotDivisibleBy4 { byte_count } => write!(
                f,
                "window icon byte count {byte_count} is not divisible by 4"
            ),
            Self::DimensionsMismatch {
                width,
                height,
                pixel_count,
            } => write!(
                f,
                "window icon {width}x{height} expects {} pixels, got {pixel_count}",
                (*width as usize) * (*height as usize)
            ),
        }
    }
}

impl std::error::Error for WindowIconError {}

fn registered_icon_slot() -> &'static Mutex<Option<WindowIcon>> {
    static SLOT: OnceLock<Mutex<Option<WindowIcon>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn registered_icon_guard() -> std::sync::MutexGuard<'static, Option<WindowIcon>> {
    registered_icon_slot()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Process-wide application identity. Used when a window does not set its own icon.
pub fn register_application_icon(icon: WindowIcon) {
    *registered_icon_guard() = Some(icon);
}

/// Forget a previously registered application icon.
pub fn clear_registered_application_icon() {
    *registered_icon_guard() = None;
}

fn registered_application_icon() -> Option<WindowIcon> {
    registered_icon_guard().clone()
}

/// Per-window override, else the process-wide registered icon.
pub fn resolve_window_icon(per_window: Option<&WindowIcon>) -> Option<WindowIcon> {
    per_window.cloned().or_else(registered_application_icon)
}

#[derive(Debug, Clone, PartialEq)]
pub struct WindowDescriptor {
    pub title: String,
    pub initial_size: (f64, f64),
    pub minimum_size: (f64, f64),
    /// Optional minimum client size expressed in content logical units. When
    /// set, the host multiplies it by the window's active content zoom
    /// ([`effective_minimum_size`]) whenever zoom changes, so zoomed tool and
    /// editor windows keep the same minimum content room automatically.
    pub min_content_size: Option<(f64, f64)>,
    /// Client width over client height the window keeps, or `None`. See
    /// [`WindowDescriptor::content_aspect_ratio`].
    pub content_aspect_ratio: Option<f32>,
    pub initial_position: Option<(f64, f64)>,
    pub maximized: bool,
    pub transparent: bool,
    /// Desktop shadow; does not add client padding or alter input regions.
    pub shadow: crate::WindowShadow,
    /// Initial visibility, applied only after document initialization succeeds.
    pub visible: bool,
    pub always_on_top: bool,
    /// Enter fullscreen when the window is first shown. If the display is no
    /// longer connected the window opens without fullscreen.
    pub fullscreen: Option<FullscreenRequest>,
    /// Whether initially showing this window may activate it.
    pub focus_on_show: bool,
    /// Keep the complete restored frame inside the nearest display work area.
    pub constrain_to_work_area: bool,
    /// Keep this window out of the taskbar. The outcome is reported through
    /// [`WindowEvent::SkipTaskbarChanged`]; platforms without a per-window
    /// taskbar entry report `Unsupported` instead of pretending.
    pub skip_taskbar: bool,
    /// Host-chosen identity for restoring this window's last frame. Window
    /// ids are not stable across process restarts; this key is.
    pub persist_key: Option<String>,
    /// Stable application/profile/workspace scope, independent of transient window IDs.
    pub restoration_scope: crate::persist::RestorationPath,
    /// Application-chosen window kind, opaque to the host. Read it back from
    /// `RuntimeProgramContext::window_tag` while building the document and in
    /// every later callback for this window, so service-allocated ids never
    /// have to be matched to requests by order.
    pub tag: Option<Arc<str>>,
    pub resizable: bool,
    pub role: WindowRole,
    pub modal: bool,
    /// Owner of an auxiliary top-level window. Desktop hosts keep it above
    /// its owner without confining it to the owner's client area. Auxiliaries
    /// inherit a topmost owner's band; their own requested level is retained
    /// when the owner returns to normal. Underlay uses the opposite ordering.
    /// An initially hidden owner does not suppress a visible auxiliary.
    pub parent: Option<WindowId>,
    /// When true, keep the platform caption instead of NanaUI client chrome.
    ///
    /// Product windows leave this false: macOS overlays a transparent titlebar
    /// and traffic lights; Windows/Linux are undecorated. Hosted examples
    /// without a custom title bar should set this so Windows still has a close
    /// button.
    pub system_caption: bool,
    /// When true (the default), frameless resizable windows automatically add
    /// outer viewport resize border strips to their native input region. Set to
    /// `false` for non-rectangular frameless windows that provide explicit
    /// `HitTestBehavior::Resize` handles on their own silhouette so transparent
    /// cutouts remain pass-through.
    pub auto_resize_border: bool,
    /// Optional insets (`[top, right, bottom, left]` in logical px) from the
    /// outer viewport to the window's visible contour when `auto_resize_border`
    /// is enabled. Keeps resize strips aligned with an inset floating silhouette
    /// while leaving any outer transparent margin pass-through (`[0.0; 4]` by default).
    pub resize_contour_insets: [f32; 4],
    /// Move this window through NanaUI's pointer-driven frame move instead of
    /// entering the platform's nested native move loop. This keeps the host
    /// event loop running while the window follows the pointer, at the cost
    /// of platform-specific native drag affordances such as Aero Snap.
    pub host_managed_drag: bool,
    /// Per-window override of the process application icon.
    pub icon: Option<WindowIcon>,
    /// How this window's frames should reach the screen.
    pub surface: WindowSurfacePreference,
    /// Requested colour space and dynamic range policy for this window's surface.
    pub presentation_policy: SurfacePresentationPolicy,
    /// Hang this window from a rectangle; see [`WindowDescriptor::popup`].
    /// The host then owns its position and caps its size: `initial_position`,
    /// `persist_key` and `constrain_to_work_area` are ignored, and
    /// `initial_size` is the size it asks for.
    pub anchor: Option<crate::PopupAnchor>,
}

/// Host-owned colour presentation request for a native surface.
///
/// The request is deliberately independent of a renderer or a device. The host
/// resolves it against the complete `SurfaceCapabilities` table at each surface
/// bind, so a window can move between displays without creating another device
/// or queue.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SurfacePresentationPolicy {
    /// Prefer the safe sRGB SDR profile, with deterministic capability fallbacks.
    #[default]
    Auto,
    /// Request sRGB SDR output.
    Sdr,
    /// Request Display-P3 SDR output, falling back through SDR profiles.
    WideGamut,
    /// Request extended-sRGB HDR output, falling back through wide-gamut and SDR.
    Hdr,
    /// Explicitly request BT.2100 PQ output. If the surface cannot present it,
    /// prefer extended-linear HDR, then encoded HDR, wide-gamut SDR and sRGB.
    /// Transparent windows use PQ only when a full-alpha format (normally
    /// fp16) is advertised; two-alpha-bit targets fall back deterministically.
    HdrPq,
    /// Explicitly request BT.2100 HLG output for a host whose output contract
    /// benefits from HLG. Uses the same deterministic fallback as [`Self::HdrPq`].
    HdrHlg,
}

/// How a window's frames should reach the screen.
///
/// This is a per-window choice on purpose: a window that wants the ordinary
/// HWND surface can still ask for [`Self::NativeWindow`] even when the process
/// runs with a composition-capable backend. Whether the process *can* present
/// through the compositor at all is the separate, process-wide GPU backend
/// question, because the backend and device are shared by every window. No
/// platform type crosses this boundary.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WindowSurfacePreference {
    /// The host picks. Uses the platform compositor visual (DirectComposition on
    /// Windows) whenever the process is composition-capable; otherwise falls
    /// back to the platform's ordinary window surface.
    #[default]
    Auto,
    /// Always the platform's ordinary window surface.
    NativeWindow,
    /// A platform compositor visual where the process can present through one.
    /// A window that cannot get it is told so rather than failing to open.
    Composition,
    /// A platform compositor visual or nothing.
    ///
    /// A window that cannot get one fails to open instead of presenting
    /// through the ordinary window surface. For hosts whose content is only
    /// correct on the compositor path and would rather not run at all than run
    /// wrong — every other window should prefer [`Self::Composition`], which
    /// reports the fallback and keeps the application alive.
    RequireComposition,
}

impl WindowSurfacePreference {
    /// Whether a window that cannot reach the compositor must fail to open
    /// rather than fall back.
    pub const fn requires_composition(self) -> bool {
        matches!(self, Self::RequireComposition)
    }
}

impl Default for WindowDescriptor {
    fn default() -> Self {
        Self::new("NanaUI")
    }
}

impl WindowDescriptor {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            initial_size: (1200.0, 800.0),
            minimum_size: (760.0, 520.0),
            min_content_size: None,
            content_aspect_ratio: None,
            initial_position: None,
            maximized: false,
            transparent: false,
            shadow: crate::WindowShadow::Auto,
            visible: true,
            always_on_top: false,
            fullscreen: None,
            focus_on_show: true,
            constrain_to_work_area: false,
            skip_taskbar: false,
            persist_key: None,
            restoration_scope: crate::persist::RestorationPath::root(),
            tag: None,
            resizable: true,
            role: WindowRole::Main,
            modal: false,
            parent: None,
            system_caption: false,
            auto_resize_border: true,
            resize_contour_insets: [0.0; 4],
            host_managed_drag: false,
            icon: None,
            surface: WindowSurfacePreference::Auto,
            presentation_policy: SurfacePresentationPolicy::Auto,
            anchor: None,
        }
    }

    /// An anchored popup window: an auxiliary top-level window of `size` hung
    /// from `anchor`, which may leave `owner`'s client area.
    ///
    /// The host places it on the preferred side of the anchor, flips and
    /// clamps it inside the work area holding the anchor, caps `size` to that
    /// work area, and places it again whenever the owner moves or resizes,
    /// the popup's own size changes or the displays change. With a
    /// [`PopupLightDismiss`](crate::PopupLightDismiss) it also dismisses the
    /// popup when focus leaves it and its owner or on an unconsumed `Escape`.
    ///
    /// The descriptor starts as a frameless, non-resizable `Tool` window owned
    /// by `owner` with no minimum size worth the name; adjust the rest
    /// (`transparent`, `always_on_top`, `focus_on_show`, `shadow`, `tag`) as
    /// for any window. Change the anchor or the size later with
    /// `WindowHandle::set_popup_anchor` and `WindowHandle::set_size`.
    pub fn popup(
        title: impl Into<String>,
        owner: WindowId,
        anchor: crate::PopupAnchor,
        size: (f64, f64),
    ) -> Self {
        Self {
            initial_size: size,
            minimum_size: (1.0, 1.0),
            resizable: false,
            role: WindowRole::Tool,
            parent: Some(owner),
            anchor: Some(anchor),
            ..Self::new(title)
        }
    }

    /// Hang this window from `anchor`, or release it with `None`. See
    /// [`Self::popup`] for the usual starting point.
    pub const fn anchor(mut self, anchor: Option<crate::PopupAnchor>) -> Self {
        self.anchor = anchor;
        self
    }

    /// Own this auxiliary window by `parent`.
    pub const fn parent(mut self, parent: Option<WindowId>) -> Self {
        self.parent = parent;
        self
    }

    /// Whether showing this window may activate it.
    pub const fn focus_on_show(mut self, enabled: bool) -> Self {
        self.focus_on_show = enabled;
        self
    }

    /// Choose how this window's frames reach the screen.
    pub const fn surface(mut self, surface: WindowSurfacePreference) -> Self {
        self.surface = surface;
        self
    }

    /// Choose the colour space and dynamic range policy for this window's surface.
    pub const fn presentation_policy(mut self, policy: SurfacePresentationPolicy) -> Self {
        self.presentation_policy = policy;
        self
    }

    pub const fn shadow(mut self, shadow: crate::WindowShadow) -> Self {
        self.shadow = shadow;
        self
    }

    pub fn system_caption(mut self, enabled: bool) -> Self {
        self.system_caption = enabled;
        self
    }

    /// Enable or disable automatic outer viewport resize border strips on
    /// frameless resizable windows (default `true`).
    pub const fn auto_resize_border(mut self, enabled: bool) -> Self {
        self.auto_resize_border = enabled;
        self
    }

    /// Sets `[top, right, bottom, left]` insets (in logical px) from the
    /// viewport edges to the visible window contour used by automatic resize
    /// strips (`[0.0; 4]` by default).
    pub const fn resize_contour_insets(mut self, insets: [f32; 4]) -> Self {
        self.resize_contour_insets = insets;
        self
    }

    /// Keep window movement in NanaUI's event loop while the primary button
    /// drags the custom title bar.
    pub const fn host_managed_drag(mut self, enabled: bool) -> Self {
        self.host_managed_drag = enabled;
        self
    }

    pub fn initial_size(mut self, width: f64, height: f64) -> Self {
        self.initial_size = (width, height);
        self
    }

    /// Keep this window above normal windows when the host presents it.
    pub const fn always_on_top(mut self, enabled: bool) -> Self {
        self.always_on_top = enabled;
        self
    }

    /// Omit this window from the platform taskbar or dock when supported.
    pub const fn skip_taskbar(mut self, enabled: bool) -> Self {
        self.skip_taskbar = enabled;
        self
    }

    /// Mark utility windows (such as a picture-in-picture player) as tools.
    pub const fn role(mut self, role: WindowRole) -> Self {
        self.role = role;
        self
    }

    pub fn minimum_size(mut self, width: f64, height: f64) -> Self {
        self.minimum_size = (width, height);
        self
    }

    /// Set the minimum client size in content logical units, automatically
    /// scaled by the window's content zoom ([`effective_minimum_size`]).
    pub fn min_content_size(mut self, width: f64, height: f64) -> Self {
        self.min_content_size = Some((width, height));
        self
    }

    /// Keep the client area at `ratio` (width over height), for a window
    /// whose content is one picture, such as a video player.
    ///
    /// The window opens at [`aspect_window_size`] of its initial (or
    /// restored) size, and its minimum becomes [`aspect_minimum_size`]: the
    /// smallest size with this ratio that breaks neither minimum edge, so give
    /// a minimum both orientations can live with (a square works for content
    /// that may be portrait). While the user drags a frame edge the opposite
    /// dimension follows. Maximized and fullscreen windows take the platform's
    /// size. Change it later with `WindowCommand::SetContentAspectRatio`.
    /// A ratio that is not finite and positive counts as `None`.
    ///
    /// Held during user resizes on Windows; elsewhere only the open size,
    /// conforming and the minimum apply.
    pub fn content_aspect_ratio(mut self, ratio: Option<f32>) -> Self {
        self.content_aspect_ratio = valid_aspect_ratio(ratio);
        self
    }

    pub fn icon(mut self, icon: WindowIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Tag this window with an application-chosen kind.
    pub fn tag(mut self, tag: impl Into<Arc<str>>) -> Self {
        self.tag = Some(tag.into());
        self
    }

    /// Remember this window's last size, position and maximized state.
    pub fn persist_key(mut self, key: impl Into<String>) -> Self {
        let key = key.into();
        self.persist_key = (!key.is_empty()).then_some(key);
        self
    }
}

/// Host-owned mouse-passthrough policy. Widgets never see the native handle.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MousePassthroughMode {
    /// Window receives pointer events normally.
    #[default]
    Off,
    /// Native hit-testing is off for the whole window. Overlay does not
    /// receive pointer events and cannot recover itself.
    Passthrough,
    /// Native hit-testing stays off while the pointer is over empty
    /// transparent client area. The host samples the global pointer and
    /// restores hit-testing over opaque or interactive content.
    Forward,
}

impl MousePassthroughMode {
    pub fn passthrough(enabled: bool) -> Self {
        if enabled {
            Self::Passthrough
        } else {
            Self::Off
        }
    }

    pub fn forward(enabled: bool) -> Self {
        if enabled { Self::Forward } else { Self::Off }
    }
}

// Commands are issued a handful of times per window lifetime, never per frame;
// boxing `Open`'s descriptor would only move the size into every caller.
#[allow(clippy::large_enum_variant)]
/// The scale of the display windows are placed by: the primary display's,
/// else the first one's.
pub fn reference_scale(displays: &[DisplayInfo]) -> Option<f64> {
    displays
        .iter()
        .find(|display| display.primary)
        .or_else(|| displays.first())
        .map(|display| display.scale_factor)
        .filter(|scale| scale.is_finite() && *scale > 0.0)
}

/// The scale turning desktop pixels into the global logical space windows
/// are placed in ([`WindowDescriptor::initial_position`],
/// [`WindowCommand::Move`]), for a window at `own_scale`: macOS places each
/// display in its own points, other desktops are one pixel grid at the
/// [`reference_scale`].
pub fn desktop_scale(own_scale: f64, reference_scale: Option<f64>) -> f64 {
    if cfg!(target_os = "macos") {
        own_scale
    } else {
        reference_scale
            .filter(|scale| scale.is_finite() && *scale > 0.0)
            .unwrap_or(own_scale)
    }
}

/// A vertical edge of a frame: the one that stays where it is while the
/// frame's width changes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum HorizontalEdge {
    #[default]
    Left,
    Right,
}

impl HorizontalEdge {
    /// The edge a span `start..start + length` keeps to grow toward the
    /// middle of `within` (`(start, length)`): the one on the side its centre
    /// is on, the left one at the middle.
    pub fn toward_middle(start: f64, length: f64, within: (f64, f64)) -> Self {
        if start + length * 0.5 > within.0 + within.1 * 0.5 {
            Self::Right
        } else {
            Self::Left
        }
    }
}

/// A span along one axis given a new length ([`resize_span`]).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SpanResize {
    pub start: f64,
    pub length: f64,
    /// The edge that stayed: pass it back when the span takes its old
    /// length again, so it returns where it was.
    pub kept: HorizontalEdge,
}

/// The span `start..start + length` changed to `new_length` within `within`
/// (`(start, length)`): edge `keep` stays, else the one that grows it toward
/// `within`'s middle ([`HorizontalEdge::toward_middle`]); it is no longer
/// than `within`, then moved back inside it. A `within` without length
/// holds nothing back.
pub fn resize_span(
    start: f64,
    length: f64,
    new_length: f64,
    within: (f64, f64),
    keep: Option<HorizontalEdge>,
) -> SpanResize {
    let bounded = within.1.is_finite() && within.1 > 0.0;
    let kept = keep.unwrap_or_else(|| HorizontalEdge::toward_middle(start, length, within));
    let new_length = if bounded {
        new_length.min(within.1)
    } else {
        new_length
    }
    .max(0.0);
    let mut new_start = match kept {
        HorizontalEdge::Left => start,
        HorizontalEdge::Right => start + length - new_length,
    };
    if bounded {
        new_start = new_start.clamp(within.0, within.0 + within.1 - new_length);
    }
    SpanResize {
        start: new_start,
        length: new_length,
        kept,
    }
}

/// Where a window sits across the display holding its centre, in the
/// window's own logical units ([`WindowGeometry::logical_size`]) from that
/// display's left edge.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DisplayPlace {
    pub left: f64,
    pub width: f64,
    pub display_width: f64,
}

/// A window given a new width on its display
/// ([`WindowGeometry::resized_sideways`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SidewaysResize {
    /// Where to move it ([`WindowCommand::Move`]); `None` when it stays or
    /// its position is unknown.
    pub position: Option<(f32, f32)>,
    /// Its new logical size: the new width, its height as it was.
    pub size: (f32, f32),
    pub kept: HorizontalEdge,
}

impl WindowGeometry {
    fn valid_scale(&self) -> f64 {
        let scale = f64::from(self.scale_factor);
        if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        }
    }

    /// Global logical units ([`WindowCommand::Move`]) per logical unit of
    /// this window.
    fn screen_per_unit(&self, displays: &[DisplayInfo]) -> f64 {
        let own = self.valid_scale();
        own / desktop_scale(own, reference_scale(displays))
    }

    /// Where this window sits across the display holding its centre (else
    /// the nearest one), in its own logical units; `None` when no display or
    /// position is known. Read from physical pixels where both sides report
    /// them, so displays at different scales still line up.
    pub fn display_place(&self, displays: &[DisplayInfo]) -> Option<DisplayPlace> {
        let own = self.valid_scale();
        let desktop = desktop_scale(own, reference_scale(displays));
        let (window, bounds, units) = match self.physical_position {
            Some((x, y)) => {
                let bounds: Vec<DisplayBounds> = displays
                    .iter()
                    .filter_map(|display| display.logical_bounds(1.0))
                    .collect();
                let size = (
                    f64::from(self.physical_size.0),
                    f64::from(self.physical_size.1),
                );
                ((f64::from(x), f64::from(y), size), bounds, own)
            }
            None => {
                let (x, y) = self.logical_position?;
                let bounds: Vec<DisplayBounds> = displays
                    .iter()
                    .filter_map(|display| display.logical_bounds(desktop))
                    .collect();
                // A window's logical units are its display's; the global
                // space counts the desktop's.
                let ratio = own / desktop;
                let size = (
                    f64::from(self.logical_size.0) * ratio,
                    f64::from(self.logical_size.1) * ratio,
                );
                ((f64::from(x), f64::from(y), size), bounds, ratio)
            }
        };
        let (x, y, size) = window;
        let centre = (x + size.0 * 0.5, y + size.1 * 0.5);
        let display = &bounds[display_index_at(centre, &bounds)?];
        Some(DisplayPlace {
            left: (x - display.position.0) / units,
            width: size.0 / units,
            display_width: display.size.0 / units,
        })
    }

    /// This window made `width` wide (its logical units) on the display
    /// holding it: edge `keep` stays, else the one that grows it toward the
    /// display's middle; at most the display's width, then moved back onto
    /// it. `margins` (left, right) of the frame, such as a transparent
    /// shadow, may lie past the display's edges and are not counted in where
    /// it grows. Pass [`SidewaysResize::kept`] back as `keep` to give an
    /// earlier width back where it was. Without a known display the frame
    /// keeps `keep` (else its left edge) and is not held back.
    pub fn resized_sideways(
        &self,
        width: f32,
        displays: &[DisplayInfo],
        margins: (f32, f32),
        keep: Option<HorizontalEdge>,
    ) -> SidewaysResize {
        let margin = f64::from(margins.0) + f64::from(margins.1);
        let inner = |frame: f64| (frame - margin).max(0.0);
        let current = f64::from(self.logical_size.0);
        let (place, within) = match self.display_place(displays) {
            Some(place) => (Some(place), (0.0, place.display_width)),
            None => (None, (0.0, 0.0)),
        };
        let start = place.map_or(0.0, |place| place.left) + f64::from(margins.0);
        let resized = resize_span(
            start,
            inner(current),
            inner(f64::from(width)),
            within,
            keep.or(place.is_none().then_some(HorizontalEdge::Left)),
        );
        let dx = resized.start - start;
        let position = self
            .logical_position
            .filter(|_| dx.abs() >= 1e-3)
            .map(|(x, y)| {
                let x = f64::from(x) + dx * self.screen_per_unit(displays);
                (x as f32, y)
            });
        SidewaysResize {
            position,
            size: ((resized.length + margin) as f32, self.logical_size.1),
            kept: resized.kept,
        }
    }
}

// `Open` carries a whole descriptor; commands are rare and never kept in bulk.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum WindowCommand {
    /// Disable native pointer hit testing. Always emits MousePassthroughChanged.
    SetMousePassthrough {
        id: WindowId,
        enabled: bool,
    },
    /// Enable host-owned Forward passthrough. Always emits MousePassthroughChanged.
    SetMousePassthroughForward {
        id: WindowId,
        enabled: bool,
    },
    Open {
        id: WindowId,
        settings: WindowDescriptor,
    },
    Close(WindowId),
    Move {
        id: WindowId,
        position: (f32, f32),
    },
    SetTitle {
        id: WindowId,
        title: String,
    },
    SetBounds {
        id: WindowId,
        position: (f32, f32),
        size: (f32, f32),
    },
    /// `None` leaves fullscreen. A display that is not connected leaves the
    /// window unchanged; `WindowHandle::set_fullscreen` reports that error.
    SetFullscreen {
        id: WindowId,
        fullscreen: Option<FullscreenRequest>,
    },
    SetMinimized {
        id: WindowId,
        minimized: bool,
    },
    SetMaximized {
        id: WindowId,
        maximized: bool,
    },
    SetAlwaysOnTop {
        id: WindowId,
        always_on_top: bool,
    },
    /// Lock the client area to `ratio` (width over height) or, with `None`,
    /// release it; see [`WindowDescriptor::content_aspect_ratio`]. A windowed
    /// window is resized to [`aspect_window_size`] of its current size at
    /// once; a maximized or fullscreen one when it returns to windowed.
    SetContentAspectRatio {
        id: WindowId,
        ratio: Option<f32>,
    },
    /// Fade the platform's native window buttons (macOS traffic lights) over
    /// `duration`; hidden buttons take no pointer input. The host keeps the
    /// state across native style changes such as leaving fullscreen.
    /// Platforms whose buttons are `AppTitleBar` controls ignore it: the
    /// application presents those with the title bar.
    SetNativeWindowControlsVisible {
        id: WindowId,
        visible: bool,
        duration: std::time::Duration,
    },
    /// Show or hide the taskbar entry. Always emits SkipTaskbarChanged.
    SetSkipTaskbar {
        id: WindowId,
        skip_taskbar: bool,
    },
    /// Per-window icon. `None` reapplies the registered or default mark.
    SetIcon {
        id: WindowId,
        icon: Option<WindowIcon>,
    },
    /// Application menu bar. `None` removes it.
    ///
    /// The menu is described by the application but installed by the host,
    /// because on Windows it belongs to a window and controls never reach a
    /// window handle. Selections come back through
    /// `nana_window::take_menu_activations`.
    SetMenuBar {
        id: WindowId,
        bar: Option<nana_ui_core::MenuBar>,
    },
    /// Open the system file dialog owned by this window.
    ///
    /// The host opens it because the dialog needs the parent window handle,
    /// which controls never reach; `PathField` still only emits
    /// `BrowseRequested`. The outcome — including a cancel — arrives through
    /// [`WindowEvent::FileDialogCompleted`], waking the host immediately.
    OpenFileDialog {
        id: WindowId,
        request: nana_ui_core::FileDialogRequest,
    },
    /// Process-wide application icon. `None` clears a registration so the default mark is used.
    SetApplicationIcon {
        icon: Option<WindowIcon>,
    },
    Focus(WindowId),
    /// Start a native window move from the current pointer gesture.
    Drag(WindowId),
    /// Have `id` take over the pointer button held on `from`: `id` is placed
    /// so that `grab`, a point in its content logical coordinates, is under
    /// the cursor, shown if it is hidden, and follows the pointer until the
    /// button is released, which focuses it. Windows focuses it as soon as
    /// it is shown; the drag goes on. With no
    /// button held on `from` (already released) it is only placed and shown.
    ///
    /// For a gesture that began as something inside one window and continues
    /// as a window of its own, such as a panel dragged out of its window.
    /// Open the new window with `visible: false` so `from` keeps the pointer
    /// until this arrives. The host follows the pointer on macOS and Windows;
    /// elsewhere the window is only shown.
    TakeHeldDrag {
        id: WindowId,
        from: WindowId,
        grab: (f32, f32),
    },
    /// Change the desktop shadow of an open window. The applied outcome is
    /// reported through the window's presentation, not assumed.
    SetShadow {
        id: WindowId,
        shadow: crate::WindowShadow,
    },
    /// Zoom everything the window's UI draws by `zoom` (1.0 is none),
    /// composed with the display scale factor: see
    /// [`WindowGeometry::content`]. The window keeps its size and is not
    /// recreated; the next frame lays the document out in the smaller
    /// logical viewport and paints it at the larger scale. Clamped to
    /// [`CONTENT_ZOOM_RANGE`].
    SetContentZoom {
        id: WindowId,
        zoom: f32,
    },
    /// Change an open window's minimum and maximum client size, in the
    /// display's logical units; `None` removes that limit (a minimum of
    /// `None` is the platform's own). A windowed window outside the new
    /// limits is resized into them at once ([`size_within_limits`]); a
    /// maximized or fullscreen one keeps the platform's size. A maximum
    /// below the minimum is raised to it. A size that is not finite and
    /// positive leaves the window's limits unchanged.
    SetSizeLimits {
        id: WindowId,
        minimum: Option<(f64, f64)>,
        maximum: Option<(f64, f64)>,
    },
    /// Change an open window's content-space minimum size (`None` clears it
    /// and falls back to `minimum_size`). When `Some`, the host scales it by
    /// the active content zoom and reapplies size limits whenever zoom changes.
    SetMinContentSize {
        id: WindowId,
        minimum: Option<(f64, f64)>,
    },
    /// Have an open window remembered at `bounds` instead of where it stands,
    /// for one that takes another frame for a while; `None` remembers it as it
    /// stands again. Only a window with [`WindowDescriptor::persist_key`] is
    /// remembered at all. Bounds that are not finite, or of no size, change
    /// nothing.
    SetRememberedBounds {
        id: WindowId,
        bounds: Option<RememberedBounds>,
    },
    /// Re-anchor an open popup window, or release it with `None`; see
    /// [`WindowDescriptor::popup`]. The window is placed again at once and
    /// the outcome arrives as [`WindowEvent::PopupPlaced`].
    SetPopupAnchor {
        id: WindowId,
        anchor: Option<crate::PopupAnchor>,
    },
}

/// The frame a window opens at next time, in the units of
/// [`WindowGeometry::logical_position`] and [`WindowGeometry::logical_size`];
/// see [`WindowCommand::SetRememberedBounds`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RememberedBounds {
    /// `None` keeps the position that is remembered already.
    pub position: Option<(f32, f32)>,
    pub size: (f32, f32),
}

impl RememberedBounds {
    /// Those of a window that stands as `geometry` says.
    pub fn of(geometry: &WindowGeometry) -> Self {
        Self {
            position: geometry.logical_position,
            size: geometry.logical_size,
        }
    }

    /// Whether a window can stand there.
    pub fn is_valid(&self) -> bool {
        let (width, height) = self.size;
        self.position
            .is_none_or(|(x, y)| x.is_finite() && y.is_finite())
            && width.is_finite()
            && height.is_finite()
            && width > 0.0
            && height > 0.0
    }
}

/// Effective minimum client size in display logical units for a window at
/// `content_zoom`.
///
/// When `min_content_size` is `Some`, it is multiplied by
/// [`valid_content_zoom`]`(content_zoom)` so the window always retains at least
/// that much content-logical space. Otherwise `minimum_size` is returned as-is.
pub fn effective_minimum_size(
    minimum_size: (f64, f64),
    min_content_size: Option<(f64, f64)>,
    content_zoom: f32,
) -> (f64, f64) {
    match min_content_size {
        Some((width, height)) => {
            let zoom = f64::from(valid_content_zoom(content_zoom));
            (width * zoom, height * zoom)
        }
        None => minimum_size,
    }
}

/// `size` brought inside `minimum` and `maximum`, each edge on its own. A
/// maximum below the minimum is raised to it: the minimum wins, as it does on
/// every platform.
pub fn size_within_limits(
    size: (f64, f64),
    minimum: Option<(f64, f64)>,
    maximum: Option<(f64, f64)>,
) -> (f64, f64) {
    let minimum = minimum.unwrap_or((0.0, 0.0));
    let maximum = maximum.map(|maximum| (maximum.0.max(minimum.0), maximum.1.max(minimum.1)));
    let edge = |value: f64, low: f64, high: Option<f64>| {
        let value = value.max(low);
        high.map_or(value, |high| value.min(high))
    };
    (
        edge(size.0, minimum.0, maximum.map(|maximum| maximum.0)),
        edge(size.1, minimum.1, maximum.map(|maximum| maximum.1)),
    )
}

/// `ratio` when it is finite and positive.
pub fn valid_aspect_ratio(ratio: Option<f32>) -> Option<f32> {
    ratio.filter(|ratio| ratio.is_finite() && *ratio > 0.0)
}

/// The minimum client size of a window locked to `ratio`: the smallest size
/// with that ratio whose edges are both at least `minimum`'s. One edge keeps
/// its minimum and the other grows, so a landscape minimum forces portrait
/// content tall; give a minimum both orientations can live with.
pub fn aspect_minimum_size(minimum: (f64, f64), ratio: f32) -> (f64, f64) {
    let ratio = f64::from(ratio);
    let width = minimum.0.max(minimum.1 * ratio);
    (width, width / ratio)
}

/// The client size a window locked to `ratio` takes from `size`.
///
/// It keeps the area of `size`, so switching between ratios and back
/// returns the same size, then scales down to fit inside `limit` (a work
/// area, when known) and up to [`aspect_minimum_size`] of `minimum`; the
/// minimum wins over the limit, as the platform's minimum would.
pub fn aspect_window_size(
    size: (f64, f64),
    ratio: f32,
    minimum: (f64, f64),
    limit: Option<(f64, f64)>,
) -> (f64, f64) {
    let ratio = f64::from(ratio);
    let area = (size.0 * size.1).max(1.0);
    let mut width = (area * ratio).sqrt();
    if let Some(limit) = limit.filter(|limit| limit.0 > 0.0 && limit.1 > 0.0) {
        width = width.min(limit.0).min(limit.1 * ratio);
    }
    let width = width.max(aspect_minimum_size(minimum, ratio as f32).0);
    (width, width / ratio)
}

pub use nana_ui_core::{
    HitTestBehavior, InputRegionOutcome, InputRegionRect, InputRegionSnapshot, NativeHitTestClass,
    WindowInteractionCapabilities, WindowResizeEdge,
};

/// Hit-test the outer frame of a client-area window. Corners win over edges.
pub fn window_resize_edge(
    logical_size: (f32, f32),
    x: f32,
    y: f32,
    thickness: f32,
) -> Option<WindowResizeEdge> {
    if !thickness.is_finite() || thickness <= 0.0 {
        return None;
    }
    let (width, height) = logical_size;
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let left = x < thickness;
    let right = x >= width - thickness;
    let top = y < thickness;
    let bottom = y >= height - thickness;
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(WindowResizeEdge::NorthWest),
        (_, true, true, _) => Some(WindowResizeEdge::NorthEast),
        (true, _, _, true) => Some(WindowResizeEdge::SouthWest),
        (_, true, _, true) => Some(WindowResizeEdge::SouthEast),
        (true, _, _, _) => Some(WindowResizeEdge::West),
        (_, true, _, _) => Some(WindowResizeEdge::East),
        (_, _, true, _) => Some(WindowResizeEdge::North),
        (_, _, _, true) => Some(WindowResizeEdge::South),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(x: i32, width: u32, scale: f64, primary: bool) -> DisplayInfo {
        DisplayInfo {
            id: DisplayId(x as u128),
            name: None,
            physical_position: Some((x, 0)),
            physical_size: Some((width, 1080)),
            scale_factor: scale,
            refresh_rate_millihertz: None,
            primary,
        }
    }

    /// A window `width` logical wide at physical `x` on a display at
    /// `scale`, placed in the global space at `desktop` per physical pixel.
    fn window_at(x: i32, width: f32, scale: f32, desktop: f32) -> WindowGeometry {
        WindowGeometry {
            physical_position: Some((x, 100)),
            physical_size: ((width * scale) as u32, (300.0 * scale) as u32),
            logical_position: Some((x as f32 / desktop, 100.0)),
            logical_size: (width, 300.0),
            scale_factor: scale,
            ..WindowGeometry::default()
        }
    }

    #[test]
    fn a_span_grows_toward_the_middle_within_its_bounds_and_gives_its_width_back() {
        let within = (0.0, 1000.0);
        // Left of the middle it keeps its left edge, right of it its right.
        let left = resize_span(100.0, 200.0, 500.0, within, None);
        assert_eq!(
            (left.start, left.length, left.kept),
            (100.0, 500.0, HorizontalEdge::Left)
        );
        let right = resize_span(700.0, 200.0, 500.0, within, None);
        assert_eq!(
            (right.start, right.length, right.kept),
            (400.0, 500.0, HorizontalEdge::Right)
        );
        // Never past its bounds: no wider than they are, moved back inside.
        let wide = resize_span(700.0, 200.0, 1400.0, within, None);
        assert_eq!((wide.start, wide.length), (0.0, 1000.0));
        let pushed = resize_span(50.0, 200.0, 500.0, within, Some(HorizontalEdge::Right));
        assert_eq!((pushed.start, pushed.length), (0.0, 500.0));
        // Given its edge back, the old width returns where it was, though
        // growing took its centre across the middle.
        let grown = resize_span(380.0, 200.0, 500.0, within, None);
        assert_eq!(grown.kept, HorizontalEdge::Left);
        let back = resize_span(grown.start, grown.length, 200.0, within, Some(grown.kept));
        assert_eq!((back.start, back.length), (380.0, 200.0));
        // Unbounded, it only keeps its edge.
        let free = resize_span(
            -50.0,
            200.0,
            5000.0,
            (0.0, 0.0),
            Some(HorizontalEdge::Right),
        );
        assert_eq!((free.start, free.length), (-4850.0, 5000.0));
    }

    #[test]
    fn a_window_widens_on_its_own_display_across_scales_and_returns_where_it_was() {
        // A primary display at 100% and one at 150% to its right.
        let displays = [display(0, 1920, 1.0, true), display(1920, 2880, 1.5, false)];
        let desktop = desktop_scale(1.5, reference_scale(&displays)) as f32;
        let window = window_at(4000, 400.0, 1.5, desktop);
        let place = window
            .display_place(&displays)
            .expect("on the second display");
        assert!((place.left - (4000.0 - 1920.0) / 1.5).abs() < 1e-3);
        assert!((place.width - 400.0).abs() < 1e-3);
        assert!((place.display_width - 1920.0).abs() < 1e-3);

        // Right of that display's middle: it keeps its right edge, moving
        // left by what it adds, in the global space's units.
        let grown = window.resized_sideways(600.0, &displays, (0.0, 0.0), None);
        assert_eq!(grown.kept, HorizontalEdge::Right);
        assert_eq!(grown.size, (600.0, 300.0));
        let start = window.logical_position.unwrap().0;
        let moved = grown.position.expect("moves left").0;
        assert!((moved - (start - 200.0 * 1.5 / desktop)).abs() < 1e-2);

        // Given that edge back, the old width returns where it was.
        let mut widened = window;
        widened.logical_size.0 = 600.0;
        widened.physical_size.0 = 900;
        widened.physical_position = Some((4000 - 300, 100));
        widened.logical_position = Some((moved, 100.0));
        let back = widened.resized_sideways(400.0, &displays, (0.0, 0.0), Some(grown.kept));
        assert_eq!(back.size, (400.0, 300.0));
        assert!((back.position.expect("moves right").0 - start).abs() < 1e-2);
    }

    #[test]
    fn a_window_grows_no_wider_than_its_display_and_its_margins_may_overhang() {
        let displays = [display(0, 1920, 1.0, true)];
        // Its shadow hangs 20 past the display's left edge; its card starts
        // at the edge, so growing keeps the frame where it is.
        let window = window_at(-20, 440.0, 1.0, 1.0);
        let grown = window.resized_sideways(840.0, &displays, (20.0, 20.0), None);
        assert_eq!((grown.kept, grown.position), (HorizontalEdge::Left, None));
        assert_eq!(grown.size.0, 840.0);
        // Its card is never wider than the display; the margins come on top.
        let widest = window.resized_sideways(5000.0, &displays, (20.0, 20.0), None);
        assert_eq!(widest.size.0, 1920.0 + 40.0);
        assert_eq!(widest.position, None);
    }

    #[test]
    fn a_window_on_no_known_display_keeps_its_edge() {
        let window = window_at(100, 400.0, 1.0, 1.0);
        assert_eq!(window.display_place(&[]), None);
        let left = window.resized_sideways(600.0, &[], (0.0, 0.0), None);
        assert_eq!(
            (left.kept, left.position, left.size.0),
            (HorizontalEdge::Left, None, 600.0)
        );
        let right = window.resized_sideways(600.0, &[], (0.0, 0.0), Some(HorizontalEdge::Right));
        assert_eq!(right.position, Some((-100.0, 100.0)));
    }

    #[test]
    fn a_size_is_brought_inside_its_limits_and_the_minimum_wins() {
        let min = Some((400.0, 300.0));
        let max = Some((1200.0, 900.0));
        assert_eq!(size_within_limits((800.0, 600.0), min, max), (800.0, 600.0));
        assert_eq!(
            size_within_limits((200.0, 1000.0), min, max),
            (400.0, 900.0)
        );
        assert_eq!(
            size_within_limits((2000.0, 100.0), min, None),
            (2000.0, 300.0)
        );
        assert_eq!(
            size_within_limits((2000.0, 100.0), None, max),
            (1200.0, 100.0)
        );
        // A maximum under the minimum is raised to it.
        assert_eq!(
            size_within_limits((100.0, 100.0), Some((500.0, 500.0)), Some((300.0, 800.0))),
            (500.0, 500.0)
        );
    }

    #[test]
    fn content_zoom_composes_with_the_display_scale_and_keeps_the_window() {
        let window = WindowGeometry {
            physical_position: Some((100, 50)),
            physical_size: (1600, 1200),
            logical_position: Some((50.0, 25.0)),
            logical_size: (800.0, 600.0),
            scale_factor: 2.0,
            maximized: true,
            chrome_controls_inset: WindowChromeControlsInset {
                leading: 78.0,
                trailing: 0.0,
                top: 36.0,
            },
        };
        let content = window.content(1.25);
        assert_eq!(content.scale_factor, 2.5);
        assert_eq!(content.logical_size, (640.0, 480.0));
        assert_eq!(
            content.chrome_controls_inset(),
            WindowChromeControlsInset {
                leading: 78.0 / 1.25,
                trailing: 0.0,
                top: 36.0 / 1.25,
            }
        );
        // The surface and the window's place on the desktop are unchanged.
        assert_eq!(content.physical_size, window.physical_size);
        assert_eq!(content.physical_position, window.physical_position);
        assert_eq!(content.logical_position, window.logical_position);
        assert!(content.maximized);
        // Logical size times scale is still the surface.
        assert_eq!(content.logical_size.0 * content.scale_factor, 1600.0);
        assert_eq!(window.content(1.0), window);
        assert_eq!(window.content(f32::NAN), window);
        assert_eq!(window.content(100.0).scale_factor, 10.0);
        assert_eq!(valid_content_zoom(0.0), 1.0);
        assert_eq!(valid_content_zoom(0.1), 0.25);
    }

    #[test]
    fn client_chrome_is_the_default_window_contract() {
        let settings = WindowDescriptor::new("Scene");
        assert!(!settings.system_caption);
        assert!(!settings.host_managed_drag);
        assert!(
            WindowDescriptor::new("Tool")
                .host_managed_drag(true)
                .host_managed_drag
        );
        assert!(!settings.skip_taskbar);
        assert!(settings.icon.is_none());
        assert!(matches!(
            WindowCommand::Drag(WindowId::PRIMARY),
            WindowCommand::Drag(_)
        ));
        assert_eq!(MousePassthroughMode::default(), MousePassthroughMode::Off);
        assert_eq!(
            MousePassthroughMode::forward(true),
            MousePassthroughMode::Forward
        );
        assert_eq!(
            MousePassthroughMode::passthrough(false),
            MousePassthroughMode::Off
        );
    }

    #[test]
    fn window_resize_edge_prefers_corners_and_ignores_the_interior() {
        let size = (200.0, 100.0);
        let hit = [
            (2.0, 50.0, Some(WindowResizeEdge::West)),
            (198.0, 50.0, Some(WindowResizeEdge::East)),
            (100.0, 2.0, Some(WindowResizeEdge::North)),
            (100.0, 98.0, Some(WindowResizeEdge::South)),
            (2.0, 2.0, Some(WindowResizeEdge::NorthWest)),
            (198.0, 2.0, Some(WindowResizeEdge::NorthEast)),
            (2.0, 98.0, Some(WindowResizeEdge::SouthWest)),
            (198.0, 98.0, Some(WindowResizeEdge::SouthEast)),
            (100.0, 50.0, None),
            (8.0, 50.0, None),
        ];
        for (x, y, expected) in hit {
            assert_eq!(window_resize_edge(size, x, y, 8.0), expected);
        }
        assert_eq!(window_resize_edge(size, 100.0, 50.0, 0.0), None);
        assert_eq!(window_resize_edge((0.0, 100.0), 0.0, 0.0, 8.0), None);
    }

    #[test]
    fn window_icon_rejects_mismatched_rgba() {
        assert!(WindowIcon::from_rgba(vec![1, 2, 3], 1, 1).is_err());
        assert!(WindowIcon::from_rgba(vec![1, 2, 3, 4], 0, 1).is_err());
        assert_eq!(
            WindowIcon::from_rgba(vec![1, 2, 3, 4], 1, 1).unwrap().width,
            1
        );
    }

    #[test]
    fn registered_icon_is_used_when_window_does_not_override() {
        clear_registered_application_icon();
        let icon = WindowIcon::from_rgba(vec![10, 20, 30, 40], 1, 1).unwrap();
        register_application_icon(icon.clone());
        assert_eq!(resolve_window_icon(None), Some(icon.clone()));
        let overlay = WindowIcon::from_rgba(vec![9, 8, 7, 6], 1, 1).unwrap();
        assert_eq!(resolve_window_icon(Some(&overlay)), Some(overlay));
        clear_registered_application_icon();
        assert!(resolve_window_icon(None).is_none());
    }

    #[test]
    fn window_identity_is_backend_neutral_and_stable() {
        assert_eq!(WindowId::PRIMARY.0, 0);
        assert!(WindowId(2) > WindowId(1));
    }

    #[test]
    fn lifecycle_and_text_input_contracts_are_backend_neutral() {
        let geometry = WindowGeometry {
            logical_size: (1280.0, 720.0),
            physical_size: (2560, 1440),
            scale_factor: 2.0,
            ..WindowGeometry::default()
        };
        assert!(matches!(
            WindowEvent::Ready {
                id: WindowId::PRIMARY,
                geometry,
            },
            WindowEvent::Ready { geometry, .. } if geometry.scale_factor == 2.0
        ));
    }

    #[test]
    fn clamp_position_keeps_frames_that_overlap_any_display() {
        let main = [DisplayBounds {
            position: (0.0, 0.0),
            size: (1920.0, 1080.0),
        }];
        assert_eq!(
            clamp_position_to_displays((100.0, 80.0), (888.0, 586.0), &main),
            (100.0, 80.0)
        );
        assert_eq!(
            clamp_position_to_displays((1800.0, 900.0), (888.0, 586.0), &main),
            (1800.0, 900.0)
        );
    }

    #[test]
    fn clamp_position_pulls_frames_from_disconnected_displays_back_in() {
        let main = [DisplayBounds {
            position: (0.0, 0.0),
            size: (1920.0, 1080.0),
        }];
        let side = [
            main[0],
            DisplayBounds {
                position: (1920.0, 0.0),
                size: (1080.0, 1920.0),
            },
        ];
        assert_eq!(
            clamp_position_to_displays((2100.0, 40.0), (888.0, 586.0), &side),
            (2100.0, 40.0)
        );
        assert_eq!(
            clamp_position_to_displays((2100.0, 40.0), (888.0, 586.0), &main),
            (1032.0, 40.0)
        );
        assert_eq!(
            clamp_position_to_displays((-2000.0, -1000.0), (888.0, 586.0), &main),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_position_to_displays((5000.0, 100.0), (888.0, 586.0), &side),
            (2112.0, 100.0)
        );
    }

    #[test]
    fn clamp_position_anchors_oversized_frames_and_passthrough_empty_displays() {
        let main = [DisplayBounds {
            position: (0.0, 0.0),
            size: (1920.0, 1080.0),
        }];
        assert_eq!(
            clamp_position_to_displays((-3000.0, 2000.0), (3000.0, 2000.0), &main),
            (0.0, 0.0)
        );
        assert_eq!(
            clamp_position_to_displays((5000.0, 5000.0), (888.0, 586.0), &[]),
            (5000.0, 5000.0)
        );
    }

    #[test]
    fn clamp_position_keeps_top_band_reachable_while_allowing_side_overhangs() {
        let single = [DisplayBounds {
            position: (0.0, 0.0),
            size: (1920.0, 1040.0),
        }];
        // Title bar dragged above top edge is clamped back onto the display top.
        assert_eq!(
            clamp_position_to_displays((100.0, -48.0), (1280.0, 800.0), &single),
            (100.0, 0.0)
        );
        // Pushed below the bottom leaves the top band unreachable; lift just enough.
        assert_eq!(
            clamp_position_to_displays((100.0, 1030.0), (1280.0, 800.0), &single),
            (100.0, 1004.0)
        );
        // Intentional partial right overhang keeps x untouched while top band is reachable.
        assert_eq!(
            clamp_position_to_displays((1500.0, 100.0), (800.0, 600.0), &single),
            (1500.0, 100.0)
        );

        // Top taskbar work area begins at y=40.
        let top_taskbar = [DisplayBounds {
            position: (0.0, 40.0),
            size: (1920.0, 1000.0),
        }];
        assert_eq!(
            clamp_position_to_displays((100.0, 0.0), (1280.0, 800.0), &top_taskbar),
            (100.0, 40.0)
        );

        // Vertically stacked displays: y=-48 belongs to the upper monitor; y=-1120 clamps to its top.
        let stacked = [
            DisplayBounds {
                position: (0.0, -1080.0),
                size: (1920.0, 1080.0),
            },
            DisplayBounds {
                position: (0.0, 0.0),
                size: (1920.0, 1040.0),
            },
        ];
        assert_eq!(
            clamp_position_to_displays((100.0, -48.0), (1280.0, 800.0), &stacked),
            (100.0, -48.0)
        );
        assert_eq!(
            clamp_position_to_displays((100.0, -1120.0), (1280.0, 800.0), &stacked),
            (100.0, -1080.0)
        );

        // Horizontally staggered displays.
        let staggered = [
            DisplayBounds {
                position: (0.0, 0.0),
                size: (1920.0, 1080.0),
            },
            DisplayBounds {
                position: (1920.0, 200.0),
                size: (1920.0, 1080.0),
            },
        ];
        assert_eq!(
            clamp_position_to_displays((2100.0, 100.0), (1280.0, 800.0), &staggered),
            (2100.0, 200.0)
        );
        assert_eq!(
            clamp_position_to_displays((1700.0, 100.0), (800.0, 600.0), &staggered),
            (1700.0, 100.0)
        );
    }
    #[test]
    fn strict_restore_keeps_controls_reachable_and_resizes_oversized_frames() {
        let screens = [DisplayBounds {
            position: (0.0, 40.0),
            size: (1920.0, 1000.0),
        }];
        assert_eq!(
            fit_window_to_displays((1800.0, -100.0), (420.0, 640.0), &screens),
            ((1500.0, 40.0), (420.0, 640.0))
        );
        assert_eq!(
            fit_window_to_displays((5000.0, 2000.0), (3000.0, 2000.0), &screens),
            ((0.0, 40.0), (1920.0, 1000.0))
        );
        assert_eq!(
            fit_window_to_displays((500.0, 100.0), (420.0, 640.0), &screens),
            ((500.0, 100.0), (420.0, 640.0))
        );
    }

    #[test]
    fn an_aspect_minimum_grows_one_edge_and_keeps_the_other() {
        assert_eq!(aspect_minimum_size((320.0, 320.0), 2.0), (640.0, 320.0));
        assert_eq!(aspect_minimum_size((320.0, 320.0), 0.5), (320.0, 640.0));
        // A landscape minimum makes portrait content tall.
        assert_eq!(aspect_minimum_size((640.0, 360.0), 0.5), (640.0, 1280.0));
    }

    #[test]
    fn an_aspect_size_keeps_the_area_so_switching_back_returns_the_same_size() {
        let wide = aspect_window_size((960.0, 540.0), 16.0 / 9.0, (320.0, 320.0), None);
        assert!((wide.0 - 960.0).abs() < 1e-3 && (wide.1 - 540.0).abs() < 1e-3);
        let tall = aspect_window_size(wide, 9.0 / 16.0, (320.0, 320.0), None);
        assert!((tall.0 - 540.0).abs() < 1e-3 && (tall.1 - 960.0).abs() < 1e-3);
        let back = aspect_window_size(tall, 16.0 / 9.0, (320.0, 320.0), None);
        assert!((back.0 - 960.0).abs() < 1e-3 && (back.1 - 540.0).abs() < 1e-3);
    }

    #[test]
    fn an_aspect_size_fits_the_limit_but_not_below_the_minimum() {
        // A portrait video on a 1366 x 728 work area fits its height.
        let fitted = aspect_window_size((960.0, 540.0), 0.5, (200.0, 200.0), Some((1366.0, 728.0)));
        assert_eq!(fitted, (364.0, 728.0));
        // The minimum wins over a work area too small for it.
        let floor = aspect_window_size((960.0, 540.0), 1.0, (500.0, 500.0), Some((400.0, 400.0)));
        assert_eq!(floor, (500.0, 500.0));
    }

    #[test]
    fn an_invalid_aspect_ratio_is_no_lock() {
        let descriptor = WindowDescriptor::new("Player").content_aspect_ratio(Some(f32::NAN));
        assert_eq!(descriptor.content_aspect_ratio, None);
        let descriptor = descriptor.content_aspect_ratio(Some(0.0));
        assert_eq!(descriptor.content_aspect_ratio, None);
        let descriptor = descriptor.content_aspect_ratio(Some(1.5));
        assert_eq!(descriptor.content_aspect_ratio, Some(1.5));
    }

    #[test]
    fn window_descriptor_presentation_policy_defaults_to_auto_and_sets_policy() {
        let descriptor = WindowDescriptor::new("Color");
        assert_eq!(
            descriptor.presentation_policy,
            SurfacePresentationPolicy::Auto
        );
        let hdr = descriptor.presentation_policy(SurfacePresentationPolicy::Hdr);
        assert_eq!(hdr.presentation_policy, SurfacePresentationPolicy::Hdr);
    }

    #[test]
    fn screen_to_content_point_handles_macos_and_multi_dpi_windows_with_zoom() {
        let target = WindowGeometry {
            physical_position: Some((300, 150)),
            physical_size: (600, 450),
            logical_position: Some((200.0, 100.0)),
            logical_size: (400.0, 300.0),
            scale_factor: 1.5,
            maximized: false,
            chrome_controls_inset: WindowChromeControlsInset::ZERO,
        };
        // macOS per-display logical space: ignores reference_scale, divides only by zoom.
        let mac_pt = target
            .screen_to_content_point_for([325.0, 225.0], 1.25, Some(2.0), true)
            .expect("inside window");
        assert!((mac_pt[0] - 100.0).abs() < 1e-4 && (mac_pt[1] - 100.0).abs() < 1e-4);
        assert_eq!(
            target.content_to_screen_point_for(mac_pt, 1.25, Some(2.0), true),
            Some([325.0, 225.0])
        );

        // Windows/Linux shared desktop grid (primary scale = 2.0, target scale = 1.5):
        // client_ratio = (1.5 / 2.0) * 1.25 = 0.9375.
        let win_pt = target
            .screen_to_content_point_for([293.75, 193.75], 1.25, Some(2.0), false)
            .expect("inside window");
        assert!((win_pt[0] - 100.0).abs() < 1e-4 && (win_pt[1] - 100.0).abs() < 1e-4);
        let roundtrip = target
            .content_to_screen_point_for(win_pt, 1.25, Some(2.0), false)
            .unwrap();
        assert!((roundtrip[0] - 293.75).abs() < 1e-4 && (roundtrip[1] - 193.75).abs() < 1e-4);

        // Outside bounds or non-finite returns None.
        assert_eq!(
            target.screen_to_content_point_for([199.0, 150.0], 1.0, None, true),
            None
        );
        assert_eq!(
            target.screen_to_content_point_for([f32::NAN, 150.0], 1.0, None, true),
            None
        );
    }

    #[test]
    fn effective_minimum_size_scales_min_content_size_by_zoom() {
        assert_eq!(
            effective_minimum_size((760.0, 520.0), None, 1.5),
            (760.0, 520.0)
        );
        assert_eq!(
            effective_minimum_size((760.0, 520.0), Some((400.0, 300.0)), 1.5),
            (600.0, 450.0)
        );
        assert_eq!(
            effective_minimum_size((760.0, 520.0), Some((400.0, 300.0)), f32::NAN),
            (400.0, 300.0)
        );
        let desc = WindowDescriptor::new("Editor").min_content_size(420.0, 320.0);
        assert_eq!(desc.min_content_size, Some((420.0, 320.0)));
    }

    #[test]
    fn fullscreen_surface_handoff_rules_distinguish_macos_space_fullscreen() {
        assert!(FullscreenMode::Simple.switches_surface_immediately_for(true));
        assert!(!FullscreenMode::Borderless.switches_surface_immediately_for(true));
        assert!(FullscreenMode::Simple.switches_surface_immediately_for(false));
        assert!(FullscreenMode::Borderless.switches_surface_immediately_for(false));

        assert!(!prefers_native_opaque_surface_for(None, true));
        assert!(prefers_native_opaque_surface_for(
            Some(FullscreenMode::Simple),
            true
        ));
        assert!(!prefers_native_opaque_surface_for(
            Some(FullscreenMode::Borderless),
            true
        ));
        assert!(prefers_native_opaque_surface_for(None, false));
        assert!(prefers_native_opaque_surface_for(
            Some(FullscreenMode::Borderless),
            false
        ));
    }
}
