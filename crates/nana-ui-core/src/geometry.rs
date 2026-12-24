use serde::{Deserialize, Serialize};

/// Fixed chrome dimensions used by the NanaUI application shell.
pub const TITLE_BAR_HEIGHT: f32 = 36.0;
pub const RESIZE_HANDLE_SIZE: f32 = 8.0;
/// Square size of the shell's rounded icon buttons.
pub const WINDOW_CONTROL_WIDTH: f32 = 28.0;
/// Gap between custom Minimize / Maximize / Close buttons.
pub const WINDOW_CONTROL_GAP: f32 = 2.0;
/// Horizontal inset on each side of the custom window-control group.
pub const WINDOW_CONTROL_PADDING: f32 = 6.0;

/// Trailing width of the three custom caption buttons, including gaps and insets.
pub const fn custom_window_controls_width() -> f32 {
    WINDOW_CONTROL_WIDTH * 3.0 + WINDOW_CONTROL_GAP * 2.0 + WINDOW_CONTROL_PADDING * 2.0
}

/// A backend-neutral logical-pixel position.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LogicalPoint {
    pub x: f32,
    pub y: f32,
}

impl LogicalPoint {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// How a source image or host texture maps into its layout box.
///
/// This is the one fit contract of replaced content (Issue #202): an image's
/// `object-fit` ([`crate::BackgroundImageFit::object_fit`]), a video, a host
/// texture, a thumbnail and an image viewer all size their picture with
/// [`Self::fitted_size`]. Fit is paint: it reads the box layout gave the node
/// and never feeds back into it. The painter samples the full source into the
/// destination rect and clips to the layout box — no extra GPU copy. [`Self::Fill`] stretches. [`Self::Contain`]
/// letterboxes. [`Self::Cover`] overflow-crops. [`Self::None`] keeps intrinsic
/// size. [`Self::ScaleDown`] is `none` or `contain`, whichever is smaller.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ContentFit {
    /// Stretch the source to the layout box (`object-fit: fill`).
    #[default]
    Fill,
    /// Keep the source aspect ratio and letterbox inside the layout box.
    Contain,
    /// Keep the source aspect ratio and overflow-crop to fill the layout box.
    Cover,
    /// Keep the source's intrinsic size, centered (`object-fit: none`).
    None,
    /// `none` when the source fits, otherwise `contain` (`object-fit: scale-down`).
    ScaleDown,
}

impl ContentFit {
    /// Parse a CSS `object-fit` keyword. Unknown or empty values are `None`.
    pub fn from_object_fit(value: &str) -> Option<Self> {
        match value
            .trim()
            .trim_end_matches("!important")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "fill" => Some(Self::Fill),
            "contain" => Some(Self::Contain),
            "cover" => Some(Self::Cover),
            "none" => Some(Self::None),
            "scale-down" => Some(Self::ScaleDown),
            _ => None,
        }
    }
}

/// How an image is prepared for sampling when it is drawn at a size other
/// than its own.
///
/// [`Self::Resample`] is the default: a `url(...)` image is resampled off the
/// frame path to the device-pixel size it is painted at and sampled from that
/// one level. [`Self::Mipmap`] keeps the decoded size, builds a mip chain and
/// samples it trilinearly — for an image shown at several sizes at once, or
/// whose size keeps changing (zoom, scale animation).
///
/// For a HostTexture the host owns the pixels: the default expects the host to
/// size its texture from `HostTextureRegistry::painted_extent`, and
/// [`Self::Mipmap`] switches the node to trilinear sampling of the mip chain
/// the host supplies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ImageSampling {
    /// One level at the painted device-pixel size, bilinear.
    #[default]
    Resample,
    /// Decoded size plus a mip chain, trilinear.
    Mipmap,
    /// Unfiltered nearest-neighbor sampling at natural decoded resolution.
    Nearest,
}

/// A logical-pixel rectangle that can be handed to a content view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl LogicalRect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width: width.max(0.0),
            height: height.max(0.0),
        }
    }

    /// Destination rect for sampling `content_width`×`content_height` with
    /// `fit`: [`ContentFit::fitted_size`], centered in this rect.
    pub fn fitted(self, content_width: f32, content_height: f32, fit: ContentFit) -> Self {
        match fit.fit_within(self.width, self.height, content_width, content_height) {
            Some((width, height)) => LogicalRect::new(
                self.x + (self.width - width) * 0.5,
                self.y + (self.height - height) * 0.5,
                width,
                height,
            ),
            None => self,
        }
    }
}

impl ContentFit {
    /// The size a `content_width`×`content_height` source is drawn at in a
    /// `frame_width`×`frame_height` box. A source with no usable size, or a
    /// box with no area under a ratio-keeping fit, fills the box.
    pub fn fitted_size(
        self,
        frame_width: f32,
        frame_height: f32,
        content_width: f32,
        content_height: f32,
    ) -> (f32, f32) {
        self.fit_within(frame_width, frame_height, content_width, content_height)
            .unwrap_or((frame_width, frame_height))
    }

    /// [`Self::fitted_size`], or `None` where the source fills the box.
    fn fit_within(
        self,
        frame_width: f32,
        frame_height: f32,
        content_width: f32,
        content_height: f32,
    ) -> Option<(f32, f32)> {
        let usable = content_width.is_finite()
            && content_height.is_finite()
            && content_width > 0.0
            && content_height > 0.0;
        // The source's aspect ratio, and whether it is wider than the box's.
        let aspects = || {
            if !usable || frame_width <= 0.0 || frame_height <= 0.0 {
                return None;
            }
            let frame_aspect = frame_width / frame_height;
            let content_aspect = content_width / content_height;
            (frame_aspect.is_finite() && content_aspect.is_finite())
                .then_some((content_aspect, content_aspect > frame_aspect))
        };
        let contain = || {
            aspects().map(|(aspect, wider)| {
                if wider {
                    (frame_width, frame_width / aspect)
                } else {
                    (frame_height * aspect, frame_height)
                }
            })
        };
        match self {
            Self::Fill => None,
            Self::Contain => contain(),
            Self::Cover => aspects().map(|(aspect, wider)| {
                if wider {
                    (frame_height * aspect, frame_height)
                } else {
                    (frame_width, frame_width / aspect)
                }
            }),
            Self::None => usable.then_some((content_width, content_height)),
            Self::ScaleDown
                if usable && content_width <= frame_width && content_height <= frame_height =>
            {
                Some((content_width, content_height))
            }
            Self::ScaleDown => contain(),
        }
    }
}

/// A physical-pixel rectangle derived from a logical rectangle and scale factor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysicalRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[cfg(test)]
mod tests {
    use super::{
        LogicalRect, WINDOW_CONTROL_GAP, WINDOW_CONTROL_WIDTH, custom_window_controls_width,
    };

    #[test]
    fn custom_window_controls_span_three_caption_buttons() {
        assert_eq!(WINDOW_CONTROL_WIDTH, 28.0);
        assert_eq!(WINDOW_CONTROL_GAP, 2.0);
        assert_eq!(custom_window_controls_width(), 100.0);
    }

    #[test]
    fn logical_rect_never_exposes_negative_dimensions() {
        let rect = LogicalRect::new(10.0, 20.0, -4.0, -8.0);
        assert_eq!(rect.width, 0.0);
        assert_eq!(rect.height, 0.0);
    }

    #[test]
    fn contain_letterboxes_a_wide_source_in_a_tall_frame() {
        use super::ContentFit;
        let frame = LogicalRect::new(10.0, 20.0, 100.0, 200.0);
        assert_eq!(frame.fitted(200.0, 100.0, ContentFit::Fill), frame);
        let contained = frame.fitted(200.0, 100.0, ContentFit::Contain);
        assert_eq!(contained.x, 10.0);
        assert_eq!(contained.width, 100.0);
        assert!((contained.height - 50.0).abs() < f32::EPSILON);
        assert!((contained.y - 95.0).abs() < f32::EPSILON);
    }

    #[test]
    fn contain_letterboxes_a_tall_source_in_a_wide_frame() {
        use super::ContentFit;
        let frame = LogicalRect::new(0.0, 0.0, 200.0, 100.0);
        let contained = frame.fitted(50.0, 100.0, ContentFit::Contain);
        assert_eq!(contained.y, 0.0);
        assert_eq!(contained.height, 100.0);
        assert!((contained.width - 50.0).abs() < f32::EPSILON);
        assert!((contained.x - 75.0).abs() < f32::EPSILON);
    }

    #[test]
    fn cover_crops_a_wide_source_in_a_tall_frame() {
        use super::ContentFit;
        let frame = LogicalRect::new(10.0, 20.0, 100.0, 200.0);
        let covered = frame.fitted(200.0, 100.0, ContentFit::Cover);
        assert_eq!(covered.y, 20.0);
        assert_eq!(covered.height, 200.0);
        assert!((covered.width - 400.0).abs() < f32::EPSILON);
        assert!((covered.x - (10.0 - 150.0)).abs() < f32::EPSILON);
    }

    #[test]
    fn none_centers_intrinsic_size() {
        use super::ContentFit;
        let frame = LogicalRect::new(0.0, 0.0, 200.0, 100.0);
        let dest = frame.fitted(50.0, 40.0, ContentFit::None);
        assert!((dest.x - 75.0).abs() < f32::EPSILON);
        assert!((dest.y - 30.0).abs() < f32::EPSILON);
        assert_eq!(dest.width, 50.0);
        assert_eq!(dest.height, 40.0);
    }

    #[test]
    fn scale_down_uses_none_when_source_fits_and_contain_when_it_does_not() {
        use super::ContentFit;
        let frame = LogicalRect::new(0.0, 0.0, 100.0, 100.0);
        let small = frame.fitted(40.0, 20.0, ContentFit::ScaleDown);
        assert_eq!(small, frame.fitted(40.0, 20.0, ContentFit::None));
        let large = frame.fitted(200.0, 100.0, ContentFit::ScaleDown);
        assert_eq!(large, frame.fitted(200.0, 100.0, ContentFit::Contain));
    }

    #[test]
    fn object_fit_keywords_map_to_content_fit() {
        use super::ContentFit;
        assert_eq!(
            ContentFit::from_object_fit("cover"),
            Some(ContentFit::Cover)
        );
        assert_eq!(
            ContentFit::from_object_fit("  CONTAIN !important "),
            Some(ContentFit::Contain)
        );
        assert_eq!(
            ContentFit::from_object_fit("scale-down"),
            Some(ContentFit::ScaleDown)
        );
        assert_eq!(ContentFit::from_object_fit("none"), Some(ContentFit::None));
        assert_eq!(ContentFit::from_object_fit("fill"), Some(ContentFit::Fill));
        assert!(ContentFit::from_object_fit("auto").is_none());
    }
}
