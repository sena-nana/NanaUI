//! Nana **Style Model** — the single styling contract every authoring path shares.
//!
//! ```text
//! CSS 子集（nana-ui-css）──► Nana Style Model（Tokens + Semantics + Layout）
//! L3 Rust API ────────────► 同一套 Model
//!                  ▼
//!            唯一绘制：Runtime / UiScene → SceneWgpuPainter
//! ```
//!
//! ## Parts
//!
//! | Part | Meaning | Lives today |
//! |------|---------|-------------|
//! | **Tokens** | Theme spacing / radius / control metrics; semantic palette roles | [`ThemeMetrics`](crate::ThemeMetrics), [`ThemeAppearance`](crate::ThemeAppearance), [`SemanticPalette`] |
//! | **Semantics** | Widget kind + control intent (`ButtonKind`, `ControlSize`, …) | [`crate::semantics`] |
//! | **Layout** | Flex/gap/padding/size intent | Workspace regions: [`crate::layout`]; box flex: [`crate::LayoutStyle`] / [`crate::LengthSpec`] / [`crate::ParentBox`]（CSS parse 在 `nana-ui-css`） |
//!
//! ## Mapping rules (do not distort)
//!
//! - Theme color / spacing / radius **tiers** → Tokens / semantic palette roles
//! - Known classes (e.g. `nana-btn--primary`) → Semantics (`WidgetKind` + props), not new tokens
//! - flex / gap / padding / sizes → Layout (`LayoutStyle` …)
//! - Arbitrary business CSS color values must **not** invent formal token roles
//!
//! ## CSS color policy
//!
//! - Known token / class names → [`SemanticColorRole`] / [`SemanticPalette`] field
//! - Unknown `#hex` / `rgb()` → **do not** write into formal ThemeTokens; CSS may keep a
//!   restricted paint hint on the CSS bridge or drop it
//!
//! ## Restricted paint hints (no second paint path)
//!
//! Arbitrary business colors are **bridge diagnostics only**. They must not:
//! - invent new ThemeTokens / palette roles
//! - open a parallel paint pipeline beside L3 NanaUI widgets
//! - enter `nana-ui` public core as CSSOM / free-form color maps
//!
//! If a value cannot map to [`SemanticColorRole`], keep it as a restricted CSS
//! paint hint or drop it. Formal appearance always goes through Tokens +
//! Semantics + Layout → L3.
//!
//! ## Non-goals
//!
//! - CSS parsing / CSSOM must not enter `nana-ui` or this crate
//! - A CSS **subset** maps into this model; that mapping stays in `nana-ui-css`

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::theme::tokens::{AccentRamp, MEDIA_FOREGROUND, MODAL_SCRIM, OpacityTokens, StateLayer};
use crate::theme::{ThemeAppearance, ThemeMetrics, UI_BASE_TEXT_SIZE, UI_METRICS};

/// Backend-neutral RGBA in 0..=1.
///
/// RGBA conversion stays in `nana-ui` (adapter layer). Arbitrary CSS
/// hex from CSS must map to an existing [`SemanticPalette`] role or stay as a
/// one-off paint hint on the bridge — never as a new formal token.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// Explicit authoring-space paint value passed across the CSS/paint boundary.
/// Semantic theme colors continue to use [`SemanticColor`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum PaintColor {
    Srgb {
        rgba: [f32; 4],
    },
    Oklch {
        l: f32,
        c: f32,
        h: Option<f32>,
        alpha: f32,
    },
    Hsv {
        h: f32,
        s: f32,
        v: f32,
        alpha: f32,
    },
    LinearScRgb {
        channels: [f32; 3],
        alpha: f32,
    },
    ThemeRole {
        role: SemanticColorRole,
    },
    ThemeMix(SemanticColorMix),
    ThemePair(ThemeColorPairRef),
}

const _: () = assert!(std::mem::size_of::<PaintColor>() <= 24);

#[derive(Debug, Clone, Copy, PartialEq)]
struct ThemeColorPair {
    light: PaintColor,
    dark: PaintColor,
}

/// Compact 4-byte interned `(light, dark)` [`PaintColor`] pair so `PaintColor`
/// stays `Copy` and within 24 bytes for dynamic `light-dark(...)` / theme rules.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThemeColorPairRef(NonZeroU32);

const _: () = assert!(std::mem::size_of::<ThemeColorPairRef>() == 4);
const _: () = assert!(std::mem::size_of::<Option<ThemeColorPairRef>>() == 4);

const PAIR_PAGE_SHIFT: usize = 10;
const PAIR_PAGE_SIZE: usize = 1 << PAIR_PAGE_SHIFT;
const PAIR_MAX_PAGES: usize = 1024;

type PairPage = [AtomicPtr<ThemeColorPair>; PAIR_PAGE_SIZE];

/// Page directory. Null pointers are all-zero bytes, so the 8 KiB table goes
/// to zero-fill instead of the executable: an array of `OnceLock`s here
/// shipped 24 KiB of initial state in `__DATA,__data` (Issue #152).
static PAIR_PAGES: [AtomicPtr<PairPage>; PAIR_MAX_PAGES] =
    [const { AtomicPtr::new(std::ptr::null_mut()) }; PAIR_MAX_PAGES];

#[derive(Default)]
struct ThemeColorPairInternTable {
    buckets: HashMap<u64, Vec<ThemeColorPairRef>>,
    next_index: u32,
}

static PAIR_INTERN: OnceLock<Mutex<ThemeColorPairInternTable>> = OnceLock::new();

fn pair_intern() -> &'static Mutex<ThemeColorPairInternTable> {
    PAIR_INTERN.get_or_init(|| Mutex::new(ThemeColorPairInternTable::default()))
}

impl ThemeColorPairRef {
    fn inner(self) -> &'static ThemeColorPair {
        let idx = (self.0.get() - 1) as usize;
        let page = PAIR_PAGES[idx >> PAIR_PAGE_SHIFT].load(Ordering::Acquire);
        assert!(!page.is_null(), "valid ThemeColorPairRef page");
        // SAFETY: `intern_theme_color_pair` publishes the leaked page with
        // `Ordering::Release` before any reference into it exists, and never
        // frees or replaces it.
        let ptr = unsafe { &*page }[idx & (PAIR_PAGE_SIZE - 1)].load(Ordering::Acquire);
        // SAFETY: `intern_theme_color_pair` publishes a non-null `Box::leak`
        // pointer with `Ordering::Release` before returning `ThemeColorPairRef`.
        unsafe { &*ptr }
    }

    pub fn light(self) -> PaintColor {
        self.inner().light
    }

    pub fn dark(self) -> PaintColor {
        self.inner().dark
    }

    pub fn pair(self) -> (PaintColor, PaintColor) {
        let pair = self.inner();
        (pair.light, pair.dark)
    }
}

impl fmt::Debug for ThemeColorPairRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pair = self.inner();
        f.debug_struct("ThemeColorPairRef")
            .field("light", &pair.light)
            .field("dark", &pair.dark)
            .finish()
    }
}

impl Serialize for ThemeColorPairRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.pair().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ThemeColorPairRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (light, dark) = <(PaintColor, PaintColor)>::deserialize(deserializer)?;
        Ok(intern_theme_color_pair(light, dark))
    }
}

fn hash_f32_canonical(val: f32, state: &mut impl Hasher) {
    let bits = if val == 0.0 { 0u32 } else { val.to_bits() };
    bits.hash(state);
}

fn hash_paint_color(color: &PaintColor, state: &mut impl Hasher) {
    match color {
        PaintColor::Srgb { rgba } => {
            0u8.hash(state);
            for v in rgba {
                hash_f32_canonical(*v, state);
            }
        }
        PaintColor::Oklch { l, c, h, alpha } => {
            1u8.hash(state);
            hash_f32_canonical(*l, state);
            hash_f32_canonical(*c, state);
            h.is_some().hash(state);
            if let Some(hue) = h {
                hash_f32_canonical(*hue, state);
            }
            hash_f32_canonical(*alpha, state);
        }
        PaintColor::Hsv { h, s, v, alpha } => {
            2u8.hash(state);
            hash_f32_canonical(*h, state);
            hash_f32_canonical(*s, state);
            hash_f32_canonical(*v, state);
            hash_f32_canonical(*alpha, state);
        }
        PaintColor::LinearScRgb { channels, alpha } => {
            3u8.hash(state);
            for c in channels {
                hash_f32_canonical(*c, state);
            }
            hash_f32_canonical(*alpha, state);
        }
        PaintColor::ThemeRole { role } => {
            4u8.hash(state);
            role.hash(state);
        }
        PaintColor::ThemeMix(mix) => {
            5u8.hash(state);
            mix.hash(state);
        }
        PaintColor::ThemePair(pair) => {
            6u8.hash(state);
            pair.hash(state);
        }
    }
}

/// Intern a `(light, dark)` [`PaintColor`] pair so [`PaintColor::ThemePair`] stays `Copy`.
pub fn intern_theme_color_pair(light: PaintColor, dark: PaintColor) -> ThemeColorPairRef {
    let candidate = ThemeColorPair { light, dark };
    let mut hasher = DefaultHasher::new();
    hash_paint_color(&light, &mut hasher);
    hash_paint_color(&dark, &mut hasher);
    let hash = hasher.finish();
    let mut table = pair_intern().lock().expect("theme color pair intern");
    if let Some(bucket) = table.buckets.get(&hash)
        && let Some(&existing) = bucket.iter().find(|r| *r.inner() == candidate)
    {
        return existing;
    }
    let idx = table.next_index;
    let page_idx = (idx as usize) >> PAIR_PAGE_SHIFT;
    let slot_idx = (idx as usize) & (PAIR_PAGE_SIZE - 1);
    assert!(
        page_idx < PAIR_MAX_PAGES,
        "theme color pair intern table overflow ({} pairs)",
        idx
    );
    // Pages are only created under the intern lock held here.
    let mut page = PAIR_PAGES[page_idx].load(Ordering::Acquire);
    if page.is_null() {
        page = Box::leak(Box::new(
            [const { AtomicPtr::new(std::ptr::null_mut()) }; PAIR_PAGE_SIZE],
        ));
        PAIR_PAGES[page_idx].store(page, Ordering::Release);
    }
    // SAFETY: a published page is leaked and lives for the process.
    let page: &'static PairPage = unsafe { &*page };
    let leaked = Box::leak(Box::new(candidate));
    page[slot_idx].store(leaked, Ordering::Release);
    table.next_index = idx + 1;
    let r = ThemeColorPairRef(NonZeroU32::new(idx + 1).expect("non-zero index"));
    table.buckets.entry(hash).or_default().push(r);
    r
}

impl PaintColor {
    pub const fn srgb(rgba: [f32; 4]) -> Self {
        Self::Srgb { rgba }
    }

    pub const fn theme_role(role: SemanticColorRole) -> Self {
        Self::ThemeRole { role }
    }

    pub fn light_dark(light: Self, dark: Self) -> Self {
        if light == dark {
            light
        } else {
            Self::ThemePair(intern_theme_color_pair(light, dark))
        }
    }

    pub const fn is_theme_dynamic(self) -> bool {
        matches!(
            self,
            Self::ThemeRole { .. } | Self::ThemeMix(_) | Self::ThemePair(_)
        )
    }

    pub fn dependency_mask(self) -> crate::theme::ThemeDependencyMask {
        match self {
            Self::ThemeRole { role } => crate::theme::ThemeDependencyMask::for_color_role(role),
            Self::ThemeMix(mix) => crate::theme::ThemeDependencyMask::for_color_mix(mix),
            Self::ThemePair(pair) => pair
                .light()
                .dependency_mask()
                .union(pair.dark().dependency_mask())
                .union(crate::theme::ThemeDependencyMask::PALETTE),
            Self::Srgb { .. }
            | Self::Oklch { .. }
            | Self::Hsv { .. }
            | Self::LinearScRgb { .. } => crate::theme::ThemeDependencyMask::NONE,
        }
    }

    pub fn resolve(self, model: StyleModelRef) -> Self {
        match self {
            Self::ThemeRole { role } => Self::Srgb {
                rgba: model.color(role).as_rgba_array(),
            },
            Self::ThemeMix(mix) => Self::Srgb {
                rgba: mix.resolve(model).as_rgba_array(),
            },
            Self::ThemePair(pair) => {
                let branch = if model.is_dark_appearance() {
                    pair.dark()
                } else {
                    pair.light()
                };
                branch.resolve(model)
            }
            static_color => static_color,
        }
    }

    pub fn resolve_srgb(self, model: StyleModelRef) -> [f32; 4] {
        self.resolve(model).to_srgb()
    }

    pub fn to_srgb(self) -> [f32; 4] {
        match self {
            Self::Srgb { rgba } => rgba,
            Self::LinearScRgb { channels, alpha } => [
                Self::gamma_encode(channels[0]),
                Self::gamma_encode(channels[1]),
                Self::gamma_encode(channels[2]),
                alpha,
            ],
            Self::Hsv { h, s, v, alpha } => hsv_to_srgb(h, s, v, alpha),
            Self::Oklch { l, c, h, alpha } => {
                let [r, g, b] = oklch_to_linear(l, c, h);
                [
                    Self::gamma_encode(r),
                    Self::gamma_encode(g),
                    Self::gamma_encode(b),
                    alpha,
                ]
            }
            Self::ThemeRole { .. } | Self::ThemeMix(_) | Self::ThemePair(_) => {
                self.resolve(StyleModelRef::default()).to_srgb()
            }
        }
    }

    pub fn to_linear_sc_rgb(self) -> ([f32; 3], f32) {
        match self {
            Self::LinearScRgb { channels, alpha } => (channels, alpha),
            Self::Oklch { l, c, h, alpha } => (oklch_to_linear(l, c, h), alpha),
            Self::Hsv { h, s, v, alpha } => {
                let [r, g, b, _] = hsv_to_srgb(h, s, v, alpha);
                (
                    [
                        Self::gamma_decode(r),
                        Self::gamma_decode(g),
                        Self::gamma_decode(b),
                    ],
                    alpha,
                )
            }
            Self::Srgb { rgba: [r, g, b, a] } => (
                [
                    Self::gamma_decode(r),
                    Self::gamma_decode(g),
                    Self::gamma_decode(b),
                ],
                a,
            ),
            Self::ThemeRole { .. } | Self::ThemeMix(_) | Self::ThemePair(_) => {
                self.resolve(StyleModelRef::default()).to_linear_sc_rgb()
            }
        }
    }

    /// Returns `true` when this color falls outside the unit `[0, 1]` sRGB cube
    /// (wide-gamut negative linear-scRGB channels or HDR `> 1.0` channels) beyond
    /// floating-point matrix rounding tolerance.
    pub fn is_extended_srgb(self) -> bool {
        const EPS: f32 = 1.0e-3;
        match self {
            Self::Srgb { rgba: [r, g, b, a] } => {
                a.is_finite()
                    && a > 0.0
                    && [r, g, b]
                        .into_iter()
                        .any(|c| c.is_finite() && (c < -EPS || c > 1.0 + EPS))
            }
            Self::Hsv { .. } | Self::ThemeRole { .. } | Self::ThemeMix(_) => false,
            Self::ThemePair(pair) => {
                pair.light().is_extended_srgb() || pair.dark().is_extended_srgb()
            }
            Self::Oklch { .. } | Self::LinearScRgb { .. } => {
                let (channels, alpha) = self.to_linear_sc_rgb();
                alpha.is_finite()
                    && alpha > 0.0
                    && channels
                        .into_iter()
                        .any(|c| c.is_finite() && (c < -EPS || c > 1.0 + EPS))
            }
        }
    }

    fn gamma_encode(v: f32) -> f32 {
        let v = v.max(0.0);
        if v <= 0.0031308 {
            (12.92 * v).clamp(0.0, 1.0)
        } else {
            (1.055 * v.powf(1.0 / 2.4) - 0.055).clamp(0.0, 1.0)
        }
    }
    fn gamma_decode(v: f32) -> f32 {
        let v = v.clamp(0.0, 1.0);
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }
}

impl From<[f32; 4]> for PaintColor {
    #[inline]
    fn from(rgba: [f32; 4]) -> Self {
        Self::Srgb { rgba }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PaintColorSlots {
    pub color: Option<PaintColor>,
    pub background: Option<PaintColor>,
    /// Shorthand/legacy border color (also used as the fallback for sides).
    pub border: Option<PaintColor>,
    /// Explicit CSS border colors in TRBL order.
    pub border_top: Option<PaintColor>,
    pub border_right: Option<PaintColor>,
    pub border_bottom: Option<PaintColor>,
    pub border_left: Option<PaintColor>,
    pub outline: Option<PaintColor>,
    pub selection_background: Option<PaintColor>,
    pub selection_color: Option<PaintColor>,
    pub placeholder_color: Option<PaintColor>,
}

crate::shared::shared_default!(PaintColorSlots);

impl PaintColorSlots {
    fn slots(&self) -> [Option<PaintColor>; 11] {
        [
            self.color,
            self.background,
            self.border,
            self.border_top,
            self.border_right,
            self.border_bottom,
            self.border_left,
            self.outline,
            self.selection_background,
            self.selection_color,
            self.placeholder_color,
        ]
    }

    fn slots_mut(&mut self) -> [&mut Option<PaintColor>; 11] {
        [
            &mut self.color,
            &mut self.background,
            &mut self.border,
            &mut self.border_top,
            &mut self.border_right,
            &mut self.border_bottom,
            &mut self.border_left,
            &mut self.outline,
            &mut self.selection_background,
            &mut self.selection_color,
            &mut self.placeholder_color,
        ]
    }

    pub fn has_extended_srgb(&self) -> bool {
        self.slots()
            .into_iter()
            .flatten()
            .any(PaintColor::is_extended_srgb)
    }

    pub fn has_dynamic_theme(&self) -> bool {
        self.slots()
            .into_iter()
            .flatten()
            .any(PaintColor::is_theme_dynamic)
    }

    pub fn resolve_theme(&mut self, model: StyleModelRef) {
        for slot in self.slots_mut() {
            if let Some(color) = slot
                && color.is_theme_dynamic()
            {
                *color = color.resolve(model);
            }
        }
    }

    pub fn dependency_mask(&self) -> crate::theme::ThemeDependencyMask {
        let mut mask = crate::theme::ThemeDependencyMask::NONE;
        for color in self.slots().into_iter().flatten() {
            mask = mask.union(color.dependency_mask());
        }
        mask
    }
}

// These constants come from the Oklab conversion matrix. Keep their full
// precision so the conversion remains stable across semantic paint paths.
#[allow(clippy::excessive_precision)]
fn oklch_to_linear(l: f32, c: f32, hue: Option<f32>) -> [f32; 3] {
    let h = hue.unwrap_or(0.0).to_radians();
    let (a, b) = (c * h.cos(), c * h.sin());
    let l_ = l + 0.3963377774 * a + 0.2158037573 * b;
    let m_ = l - 0.1055613458 * a - 0.0638541728 * b;
    let s_ = l - 0.0894841775 * a - 1.2914855480 * b;
    let (ll, mm, ss) = (l_.powi(3), m_.powi(3), s_.powi(3));
    [
        4.0767416621 * ll - 3.3077115913 * mm + 0.2309699292 * ss,
        -1.2684380046 * ll + 2.6097574011 * mm - 0.3413193965 * ss,
        -0.0041960863 * ll - 0.7034186147 * mm + 1.7076147010 * ss,
    ]
}

/// `[L, C, h°]` of an sRGB color.
#[doc(hidden)]
#[allow(clippy::excessive_precision)]
pub fn srgb_to_oklch([r, g, b, _]: [f32; 4]) -> [f32; 3] {
    let (r, g, b) = (
        PaintColor::gamma_decode(r),
        PaintColor::gamma_decode(g),
        PaintColor::gamma_decode(b),
    );
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let lightness = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let bb = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    let chroma = (a * a + bb * bb).sqrt();
    let hue = bb.atan2(a).to_degrees().rem_euclid(360.0);
    [lightness, chroma, hue]
}

#[doc(hidden)]
pub fn oklch_to_srgb(lightness: f32, chroma: f32, hue: f32) -> [f32; 4] {
    // Reduce chroma until the color fits sRGB, so a hue never clips into a
    // different-looking color.
    let mut chroma = chroma;
    loop {
        let rgb = oklch_to_linear(lightness, chroma, Some(hue));
        let fits = rgb.iter().all(|c| (-1e-4..=1.0 + 1e-4).contains(c));
        if fits || chroma <= 0.005 {
            return [
                PaintColor::gamma_encode(rgb[0]),
                PaintColor::gamma_encode(rgb[1]),
                PaintColor::gamma_encode(rgb[2]),
                1.0,
            ];
        }
        chroma -= 0.005;
    }
}

/// Hue steps from the accent, in degrees. Neighbours stay far apart so the
/// first few series read as distinct; later entries fill the gaps.
const SERIES_HUE_STEPS: [f32; 9] = [0.0, 140.0, 75.0, 300.0, 200.0, 35.0, 250.0, 105.0, 335.0];

fn hsv_to_srgb(h: f32, s: f32, v: f32, alpha: f32) -> [f32; 4] {
    let h = ((h % 360.0) + 360.0) % 360.0 / 60.0;
    let i = h.floor() as i32;
    let f = h - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    let (r, g, b) = match i.rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [r, g, b, alpha]
}

impl SemanticColor {
    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb8(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
    }

    pub const fn rgba8(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a,
        }
    }

    pub const fn as_rgba_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }

    /// Deterministic linear mix between `self` (`t = 0`) and `other` (`t = 1`).
    pub const fn mix(self, other: Self, t: f32) -> Self {
        let t = if t < 0.0 {
            0.0
        } else if t > 1.0 {
            1.0
        } else {
            t
        };
        Self {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }

    pub fn to_u8_rgba(self) -> (u8, u8, u8, u8) {
        (
            (self.r * 255.0 + 0.5) as u8,
            (self.g * 255.0 + 0.5) as u8,
            (self.b * 255.0 + 0.5) as u8,
            (self.a * 255.0 + 0.5) as u8,
        )
    }
}

/// Named roles inside [`SemanticPalette`] (Tokens slice).
///
/// CSS may map known token / class names onto these roles. Unknown hex
/// must not create new roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SemanticColorRole {
    Background,
    Surface,
    Subtle,
    /// A surface one step above [`Self::Surface`]: a card, floating menu,
    /// toast or section that sits inside a tray and reads as its own object
    /// by its fill rather than an outline. Built-in light and dark palettes
    /// lift it above `Surface`; high-contrast palettes stay flat.
    Raised,
    /// A header band across the top of a panel, section or card: the strip
    /// that carries its title and tools. Built-in palettes set it to the
    /// subtle surface, so a theme that never names it looks exactly as before.
    Header,
    Hover,
    Active,
    Selected,
    SelectedHover,
    SelectedPressed,
    Border,
    BorderSoft,
    BorderStrong,
    Text,
    Muted,
    Faint,
    Accent,
    AccentStrong,
    AccentSoft,
    AccentSoftHover,
    AccentSoftPressed,
    AccentOnSoft,
    AccentText,
    /// Fill a keyboard-focused control takes. See [`AccentRamp::focus`].
    ///
    /// [`AccentRamp::focus`]: crate::theme::AccentRamp::focus
    FocusSurface,
    /// Border colour a keyboard-focused control takes, for controls that
    /// already reserve a border width — changing a colour costs no layout,
    /// growing a border would.
    FocusBorder,
    /// Foreground on top of [`Self::FocusSurface`]. Equals `Text` wherever the
    /// focus fill is a tint, and the on-accent foreground where it is nearly
    /// solid.
    FocusText,
    /// A second, warmer accent for the few marks that should pop against the
    /// accent family — a lead action, a badge, the tail of a title rule. It is
    /// a fill: its foreground is [`Self::HighlightText`], never body text on
    /// a surface. Built-in palettes set it to the accent, so a theme that
    /// never names it looks exactly as before.
    Highlight,
    /// [`Self::Highlight`] under the pointer.
    HighlightHover,
    /// [`Self::Highlight`] while pressed.
    HighlightPressed,
    /// Foreground on top of the three highlight fills.
    HighlightText,
    Success,
    Warning,
    WarningSoft,
    WarningSoftHover,
    WarningSoftPressed,
    Danger,
    DangerSoftHover,
    DangerSoftPressed,
    /// Chrome strip. Defaults to Surface; backdrop can keep it opaque while
    /// sidebar Surface is translucent.
    Titlebar,
    /// Text and glyphs over media under the theme's media scrim, light in
    /// every mode. The theme's `EffectTokens::media_foreground`.
    OnMedia,
    /// Modal backdrop scrim behind dialogs and overlays. The theme's
    /// `EffectTokens::modal_scrim`.
    ModalScrim,
    // ---- 代码 token 角色（语义 overlay 通道；默认值见 `SemanticPalette::get`，
    // Muted/Faint 系保守起步、逐主题可覆盖）----
    /// 函数名（声明与调用点）。
    Function,
    /// 内置函数/语言预置名。
    Builtin,
    /// 类型名（struct 与类型别名并档同色）。
    Type,
    /// 变量绑定。
    Variable,
    /// 函数参数。
    Parameter,
    /// 常量声明。
    Const,
    /// 纹理绑定（一等产品概念）。
    Texture,
    /// 成员属性/字段访问。
    Property,
    /// 关键字。
    Keyword,
}

impl SemanticColorRole {
    /// Map a design-token name (`accent`, `border-soft`, `on-highlight`) onto a palette role.
    pub fn from_token_name(raw: &str) -> Option<Self> {
        let s = raw.trim().to_ascii_lowercase();
        Some(match s.as_str() {
            "background" | "bg" => Self::Background,
            "surface" | "panel" => Self::Surface,
            "subtle" => Self::Subtle,
            "raised" | "elevated" => Self::Raised,
            "header" => Self::Header,
            "hover" => Self::Hover,
            "active" | "pressed" => Self::Active,
            "selected" => Self::Selected,
            "selected-hover" => Self::SelectedHover,
            "selected-pressed" => Self::SelectedPressed,
            "border" => Self::Border,
            "border-soft" => Self::BorderSoft,
            "border-strong" => Self::BorderStrong,
            "text" | "foreground" | "fg" => Self::Text,
            "muted" | "secondary" | "ghost" => Self::Muted,
            "faint" => Self::Faint,
            "accent" | "primary" | "nana-custom-accent" => Self::Accent,
            "accent-strong" => Self::AccentStrong,
            "accent-soft" => Self::AccentSoft,
            "accent-soft-hover" => Self::AccentSoftHover,
            "accent-soft-pressed" => Self::AccentSoftPressed,
            "accent-on-soft" => Self::AccentOnSoft,
            "accent-text" | "on-accent" => Self::AccentText,
            "focus-surface" => Self::FocusSurface,
            "focus-border" => Self::FocusBorder,
            "focus-text" => Self::FocusText,
            "highlight" => Self::Highlight,
            "highlight-hover" => Self::HighlightHover,
            "highlight-pressed" => Self::HighlightPressed,
            "highlight-text" | "on-highlight" => Self::HighlightText,
            "success" => Self::Success,
            "warning" => Self::Warning,
            "warning-soft" => Self::WarningSoft,
            "warning-soft-hover" => Self::WarningSoftHover,
            "warning-soft-pressed" => Self::WarningSoftPressed,
            "danger" | "error" => Self::Danger,
            "danger-soft-hover" => Self::DangerSoftHover,
            "danger-soft-pressed" => Self::DangerSoftPressed,
            "titlebar" | "title-bar" => Self::Titlebar,
            "on-media" => Self::OnMedia,
            "modal-scrim" => Self::ModalScrim,
            _ => return None,
        })
    }
}

/// A theme-relative, premultiplied-alpha sRGB mix. Weights use basis points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticColorMix {
    first: SemanticColorRole,
    second: Option<SemanticColorRole>,
    weight: u16,
}
impl SemanticColorMix {
    pub const fn new(first: SemanticColorRole, second: SemanticColorRole, ratio: f32) -> Self {
        Self {
            first,
            second: Some(second),
            weight: Self::weight(ratio),
        }
    }
    pub const fn from_parts(
        first: SemanticColorRole,
        second: Option<SemanticColorRole>,
        weight: u16,
    ) -> Self {
        Self {
            first,
            second,
            weight,
        }
    }
    pub const fn parts(self) -> (SemanticColorRole, Option<SemanticColorRole>, u16) {
        (self.first, self.second, self.weight)
    }
    /// Mix a palette role with transparent without fading descendants.
    pub const fn alpha(role: SemanticColorRole, alpha: f32) -> Self {
        Self {
            first: role,
            second: None,
            weight: Self::weight(alpha),
        }
    }
    /// One palette role at full strength: a recipe slot that takes a mix can
    /// still name a plain role.
    pub const fn role(role: SemanticColorRole) -> Self {
        Self {
            first: role,
            second: None,
            weight: 10000,
        }
    }
    const fn weight(ratio: f32) -> u16 {
        if ratio.is_finite() {
            (ratio.clamp(0.0, 1.0) * 10000.0).round() as u16
        } else {
            0
        }
    }
    pub fn resolve(self, model: StyleModelRef) -> SemanticColor {
        let first = model.color(self.first);
        let second = self
            .second
            .map(|role| model.color(role))
            .unwrap_or(SemanticColor::rgba(0.0, 0.0, 0.0, 0.0));
        let weight = f32::from(self.weight.min(10000)) / 10000.0;
        let a = first.a * weight + second.a * (1.0 - weight);
        if a <= 0.0 {
            return SemanticColor::rgba(0.0, 0.0, 0.0, 0.0);
        }
        let channel = |x: f32, y: f32| (x * first.a * weight + y * second.a * (1.0 - weight)) / a;
        SemanticColor::rgba(
            channel(first.r, second.r),
            channel(first.g, second.g),
            channel(first.b, second.b),
            a,
        )
    }
}

/// Semantic palette roles shared across backends.
///
/// Field set mirrors the Lilia hierarchy used by `nana-ui::theme::Colors`.
/// Concrete dark/light values live here; paint maps them through Tokens.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SemanticPalette {
    pub background: SemanticColor,
    pub surface: SemanticColor,
    pub subtle: SemanticColor,
    /// See [`SemanticColorRole::Raised`].
    pub raised: SemanticColor,
    /// See [`SemanticColorRole::Header`].
    pub header: SemanticColor,
    pub hover: SemanticColor,
    pub active: SemanticColor,
    pub selected: SemanticColor,
    pub selected_hover: SemanticColor,
    pub selected_pressed: SemanticColor,
    pub border: SemanticColor,
    pub border_soft: SemanticColor,
    pub border_strong: SemanticColor,
    pub text: SemanticColor,
    pub muted: SemanticColor,
    pub faint: SemanticColor,
    pub accent: SemanticColor,
    pub accent_strong: SemanticColor,
    pub accent_soft: SemanticColor,
    pub accent_soft_hover: SemanticColor,
    pub accent_soft_pressed: SemanticColor,
    pub accent_on_soft: SemanticColor,
    pub accent_text: SemanticColor,
    pub focus_surface: SemanticColor,
    pub focus_border: SemanticColor,
    pub focus_text: SemanticColor,
    /// See [`SemanticColorRole::Highlight`].
    pub highlight: SemanticColor,
    /// See [`SemanticColorRole::HighlightHover`].
    pub highlight_hover: SemanticColor,
    /// See [`SemanticColorRole::HighlightPressed`].
    pub highlight_pressed: SemanticColor,
    /// See [`SemanticColorRole::HighlightText`].
    pub highlight_text: SemanticColor,
    pub success: SemanticColor,
    pub warning: SemanticColor,
    pub danger: SemanticColor,
}

/// The accent family the dark palette is built from. Naming it once is what
/// keeps `accent_soft` and friends from drifting off `accent`.
const ACCENT_DARK: AccentRamp = AccentRamp::DARK;
/// The light palette's accent family.
const ACCENT_LIGHT: AccentRamp = AccentRamp::LIGHT;

impl SemanticPalette {
    pub const fn dark() -> Self {
        Self {
            background: SemanticColor::rgb8(18, 19, 22),
            surface: SemanticColor::rgb8(26, 28, 32),
            subtle: SemanticColor::rgb8(38, 41, 48),
            raised: SemanticColor::rgb8(43, 47, 55),
            header: SemanticColor::rgb8(38, 41, 48),
            hover: SemanticColor::rgb8(50, 54, 64),
            active: SemanticColor::rgb8(62, 67, 79),
            selected: SemanticColor::rgb8(34, 54, 77),
            selected_hover: SemanticColor::rgb8(42, 67, 96),
            selected_pressed: SemanticColor::rgb8(27, 44, 63),
            border: SemanticColor::rgb8(75, 81, 94),
            border_soft: SemanticColor::rgb8(52, 56, 66),
            border_strong: SemanticColor::rgb8(113, 121, 136),
            text: SemanticColor::rgb8(230, 232, 236),
            muted: SemanticColor::rgb8(173, 179, 191),
            faint: SemanticColor::rgb8(146, 153, 167),
            accent: ACCENT_DARK.base,
            accent_strong: ACCENT_DARK.strong,
            accent_soft: ACCENT_DARK.soft(),
            accent_soft_hover: ACCENT_DARK.soft_hover(),
            accent_soft_pressed: ACCENT_DARK.soft_pressed(),
            accent_on_soft: ACCENT_DARK.on_soft,
            accent_text: ACCENT_DARK.text,
            focus_surface: ACCENT_DARK.focus,
            focus_border: ACCENT_DARK.base,
            // The resting `#e6e8ec` clears 4.5:1 only lightly on the 0.50
            // focus tint; white keeps comfortable headroom.
            focus_text: SemanticColor::rgba(1.0, 1.0, 1.0, 1.0),
            highlight: ACCENT_DARK.base,
            highlight_hover: ACCENT_DARK.strong,
            highlight_pressed: ACCENT_DARK.strong,
            highlight_text: ACCENT_DARK.text,
            success: SemanticColor::rgb8(63, 185, 80),
            warning: SemanticColor::rgb8(212, 168, 91),
            danger: SemanticColor::rgb8(244, 113, 116),
        }
    }

    pub const fn light() -> Self {
        Self {
            background: SemanticColor::rgb8(223, 227, 234),
            surface: SemanticColor::rgb8(235, 237, 242),
            subtle: SemanticColor::rgb8(255, 255, 255),
            raised: SemanticColor::rgb8(255, 255, 255),
            header: SemanticColor::rgb8(255, 255, 255),
            hover: SemanticColor::rgb8(212, 217, 226),
            active: SemanticColor::rgb8(197, 204, 216),
            selected: SemanticColor::rgb8(219, 234, 254),
            selected_hover: SemanticColor::rgb8(197, 222, 254),
            selected_pressed: SemanticColor::rgb8(174, 208, 253),
            border: SemanticColor::rgb8(184, 191, 204),
            border_soft: SemanticColor::rgb8(213, 217, 226),
            border_strong: SemanticColor::rgb8(130, 139, 153),
            text: SemanticColor::rgb8(24, 26, 31),
            muted: SemanticColor::rgb8(75, 82, 96),
            faint: SemanticColor::rgb8(100, 108, 122),
            accent: ACCENT_LIGHT.base,
            accent_strong: ACCENT_LIGHT.strong,
            accent_soft: ACCENT_LIGHT.soft(),
            accent_soft_hover: ACCENT_LIGHT.soft_hover(),
            accent_soft_pressed: ACCENT_LIGHT.soft_pressed(),
            accent_on_soft: ACCENT_LIGHT.on_soft,
            accent_text: ACCENT_LIGHT.text,
            focus_surface: ACCENT_LIGHT.focus,
            focus_border: ACCENT_LIGHT.strong,
            // A 0.95 fill is nearly solid accent, so the label moves onto it.
            focus_text: ACCENT_LIGHT.text,
            highlight: ACCENT_LIGHT.base,
            highlight_hover: ACCENT_LIGHT.strong,
            highlight_pressed: ACCENT_LIGHT.strong,
            highlight_text: ACCENT_LIGHT.text,
            success: SemanticColor::rgb8(16, 126, 57),
            warning: SemanticColor::rgb8(184, 119, 28),
            danger: SemanticColor::rgb8(201, 60, 60),
        }
    }

    pub const fn for_appearance(mode: ThemeAppearance) -> Self {
        match mode {
            ThemeAppearance::Dark => Self::dark(),
            ThemeAppearance::Light => Self::light(),
            ThemeAppearance::Custom => Self::dark(),
        }
    }

    /// Black, white, yellow and cyan. Opaque, so a high-contrast theme does
    /// not wash out against the desktop the way a translucent accent does.
    ///
    /// Text is white on black; muted and faint are lighter greys that still
    /// clear the text floor, so a disabled label does not read as enabled.
    /// The accent is yellow with black glyphs. Selection is a solid blue that
    /// still clears white text.
    pub const fn high_contrast() -> Self {
        let black = SemanticColor::rgb8(0, 0, 0);
        let white = SemanticColor::rgb8(255, 255, 255);
        let yellow = SemanticColor::rgb8(255, 255, 0);
        Self {
            background: black,
            surface: black,
            subtle: black,
            raised: black,
            header: black,
            hover: SemanticColor::rgb8(32, 32, 32),
            active: SemanticColor::rgb8(64, 64, 64),
            selected: SemanticColor::rgb8(0, 0, 170),
            selected_hover: SemanticColor::rgb8(0, 0, 210),
            selected_pressed: SemanticColor::rgb8(0, 0, 130),
            border: white,
            border_soft: white,
            border_strong: white,
            text: white,
            muted: SemanticColor::rgb8(208, 208, 208),
            faint: SemanticColor::rgb8(176, 176, 176),
            accent: yellow,
            accent_strong: yellow,
            accent_soft: SemanticColor::rgb8(64, 64, 0),
            accent_soft_hover: SemanticColor::rgb8(96, 96, 0),
            accent_soft_pressed: SemanticColor::rgb8(48, 48, 0),
            accent_on_soft: yellow,
            accent_text: black,
            focus_surface: yellow,
            focus_border: yellow,
            focus_text: black,
            highlight: SemanticColor::rgb8(0, 255, 255),
            highlight_hover: SemanticColor::rgb8(0, 220, 220),
            highlight_pressed: SemanticColor::rgb8(0, 180, 180),
            highlight_text: black,
            success: SemanticColor::rgb8(0, 255, 0),
            warning: yellow,
            danger: SemanticColor::rgb8(255, 64, 64),
        }
    }

    /// Black on white, for a user whose high-contrast scheme is light.
    /// Opaque like [`Self::high_contrast`]; the accent and selection are deep
    /// blues, muted and faint darker greys that still clear the text floor.
    pub const fn high_contrast_light() -> Self {
        let black = SemanticColor::rgb8(0, 0, 0);
        let white = SemanticColor::rgb8(255, 255, 255);
        let blue = SemanticColor::rgb8(0, 0, 192);
        Self {
            background: white,
            surface: white,
            subtle: white,
            raised: white,
            header: white,
            hover: SemanticColor::rgb8(228, 228, 228),
            active: SemanticColor::rgb8(204, 204, 204),
            selected: SemanticColor::rgb8(179, 215, 255),
            selected_hover: SemanticColor::rgb8(160, 200, 255),
            selected_pressed: SemanticColor::rgb8(140, 185, 255),
            border: black,
            border_soft: black,
            border_strong: black,
            text: black,
            muted: SemanticColor::rgb8(56, 56, 56),
            faint: SemanticColor::rgb8(88, 88, 88),
            accent: blue,
            accent_strong: blue,
            accent_soft: SemanticColor::rgb8(220, 220, 255),
            accent_soft_hover: SemanticColor::rgb8(204, 204, 255),
            accent_soft_pressed: SemanticColor::rgb8(188, 188, 255),
            accent_on_soft: SemanticColor::rgb8(0, 0, 160),
            accent_text: white,
            focus_surface: blue,
            focus_border: blue,
            focus_text: white,
            highlight: SemanticColor::rgb8(128, 0, 128),
            highlight_hover: SemanticColor::rgb8(110, 0, 110),
            highlight_pressed: SemanticColor::rgb8(90, 0, 90),
            highlight_text: white,
            success: SemanticColor::rgb8(0, 110, 0),
            warning: SemanticColor::rgb8(140, 80, 0),
            danger: SemanticColor::rgb8(190, 0, 0),
        }
    }

    /// The palette to paint. `high_contrast` replaces the caller's colours
    /// with the high-contrast palette of the same lightness: a light palette
    /// takes [`Self::high_contrast_light`], a dark one [`Self::high_contrast`].
    /// Otherwise the caller's palette is kept.
    pub const fn for_system_contrast(self, high_contrast: bool) -> Self {
        if !high_contrast {
            return self;
        }
        let background = self.background;
        if background.r + background.g + background.b > 1.5 {
            Self::high_contrast_light()
        } else {
            Self::high_contrast()
        }
    }

    /// Re-derive the whole accent family from one ramp.
    ///
    /// Setting `accent` alone leaves `accent_soft` / `accent_soft_hover` /
    /// `accent_soft_pressed` on the previous hue, because those three are the
    /// base accent at three alphas. Nothing enforced that before this method
    /// existed, which is why a custom accent used to produce a button whose
    /// fill and label disagreed about what the accent was.
    ///
    /// The focus and highlight roles move with the ramp where they followed
    /// the previous accent (the built-in palettes derive them from it), so a
    /// re-accented theme has no focus ring or highlight left on the old hue.
    /// A role the palette set to a colour of its own is kept.
    pub const fn with_accent_ramp(mut self, ramp: AccentRamp) -> Self {
        let old = AccentRamp::from_palette(&self);
        /// `role` moved from `from` to `to` when it was `from`.
        const fn follow(
            role: SemanticColor,
            from: SemanticColor,
            to: SemanticColor,
        ) -> SemanticColor {
            if role.r == from.r && role.g == from.g && role.b == from.b && role.a == from.a {
                to
            } else {
                role
            }
        }
        self.focus_surface = follow(self.focus_surface, old.focus, ramp.focus);
        self.focus_border = follow(
            follow(self.focus_border, old.base, ramp.base),
            old.strong,
            ramp.strong,
        );
        self.focus_text = follow(self.focus_text, old.text, ramp.text);
        self.highlight = follow(self.highlight, old.base, ramp.base);
        self.highlight_hover = follow(self.highlight_hover, old.strong, ramp.strong);
        self.highlight_pressed = follow(self.highlight_pressed, old.strong, ramp.strong);
        self.highlight_text = follow(self.highlight_text, old.text, ramp.text);
        self.accent = ramp.base;
        self.accent_strong = ramp.strong;
        self.accent_soft = ramp.soft();
        self.accent_soft_hover = ramp.soft_hover();
        self.accent_soft_pressed = ramp.soft_pressed();
        self.accent_on_soft = ramp.on_soft;
        self.accent_text = ramp.text;
        self
    }

    /// The alpha channel of the field a role names, if it names one.
    ///
    /// `None` for the derived roles (`WarningSoft`, `Titlebar`, the code-token
    /// roles): those have no field of their own, so there is nothing to write.
    /// Returning `None` rather than silently doing nothing is what lets a
    /// caller — the window backdrop, today — notice that it aimed at a role
    /// that cannot hold an alpha.
    pub fn alpha_mut(&mut self, role: SemanticColorRole) -> Option<&mut f32> {
        Some(match role {
            SemanticColorRole::Background => &mut self.background.a,
            SemanticColorRole::Surface => &mut self.surface.a,
            SemanticColorRole::Subtle => &mut self.subtle.a,
            SemanticColorRole::Raised => &mut self.raised.a,
            SemanticColorRole::Header => &mut self.header.a,
            SemanticColorRole::Hover => &mut self.hover.a,
            SemanticColorRole::Active => &mut self.active.a,
            SemanticColorRole::Selected => &mut self.selected.a,
            SemanticColorRole::SelectedHover => &mut self.selected_hover.a,
            SemanticColorRole::SelectedPressed => &mut self.selected_pressed.a,
            SemanticColorRole::Border => &mut self.border.a,
            SemanticColorRole::BorderSoft => &mut self.border_soft.a,
            SemanticColorRole::BorderStrong => &mut self.border_strong.a,
            SemanticColorRole::Text => &mut self.text.a,
            SemanticColorRole::Muted => &mut self.muted.a,
            SemanticColorRole::Faint => &mut self.faint.a,
            SemanticColorRole::Accent => &mut self.accent.a,
            SemanticColorRole::AccentStrong => &mut self.accent_strong.a,
            SemanticColorRole::AccentSoft => &mut self.accent_soft.a,
            SemanticColorRole::AccentSoftHover => &mut self.accent_soft_hover.a,
            SemanticColorRole::AccentSoftPressed => &mut self.accent_soft_pressed.a,
            SemanticColorRole::AccentOnSoft => &mut self.accent_on_soft.a,
            SemanticColorRole::AccentText => &mut self.accent_text.a,
            SemanticColorRole::FocusSurface => &mut self.focus_surface.a,
            SemanticColorRole::FocusBorder => &mut self.focus_border.a,
            SemanticColorRole::FocusText => &mut self.focus_text.a,
            SemanticColorRole::Highlight => &mut self.highlight.a,
            SemanticColorRole::HighlightHover => &mut self.highlight_hover.a,
            SemanticColorRole::HighlightPressed => &mut self.highlight_pressed.a,
            SemanticColorRole::HighlightText => &mut self.highlight_text.a,
            SemanticColorRole::Success => &mut self.success.a,
            SemanticColorRole::Warning => &mut self.warning.a,
            SemanticColorRole::Danger => &mut self.danger.a,
            _ => return None,
        })
    }

    /// Categorical data palette derived from `accent` and `surface`: the
    /// accent first, then hues at the accent's perceived lightness and shared
    /// chroma, so no series shouts over another.
    pub fn series_palette(&self) -> [[f32; 4]; 9] {
        let accent = self.accent.as_rgba_array();
        let surface = self.surface.as_rgba_array();
        let [l, c, h] = srgb_to_oklch(accent);
        let dark_surface = srgb_to_oklch(surface)[0] < 0.5;
        let lightness = if dark_surface {
            l.clamp(0.68, 0.76)
        } else {
            l.clamp(0.58, 0.68)
        };
        let chroma = c.clamp(0.10, 0.15);
        std::array::from_fn(|index| {
            if index == 0 {
                accent
            } else {
                oklch_to_srgb(lightness, chroma, h + SERIES_HUE_STEPS[index])
            }
        })
    }

    /// Resolve a role against this palette and the theme's state-layer alphas.
    ///
    /// The `opacity` argument is not ceremony. The soft warning and danger
    /// fills are the base colour at a theme-chosen alpha, and that alpha used
    /// to be a literal in this function — with the light/dark difference
    /// decided by sniffing `background.r > 0.5`. A theme with a mid-grey
    /// background got the wrong branch and no theme could move the number.
    /// Taking the alphas as an argument is what makes them a token.
    pub const fn get_in(self, role: SemanticColorRole, opacity: OpacityTokens) -> SemanticColor {
        match role {
            SemanticColorRole::Background => self.background,
            SemanticColorRole::Surface => self.surface,
            SemanticColorRole::Subtle => self.subtle,
            SemanticColorRole::Raised => self.raised,
            SemanticColorRole::Header => self.header,
            SemanticColorRole::Hover => self.hover,
            SemanticColorRole::Active => self.active,
            SemanticColorRole::Selected => self.selected,
            SemanticColorRole::SelectedHover => self.selected_hover,
            SemanticColorRole::SelectedPressed => self.selected_pressed,
            SemanticColorRole::Border => self.border,
            SemanticColorRole::BorderSoft => self.border_soft,
            SemanticColorRole::BorderStrong => self.border_strong,
            SemanticColorRole::Text => self.text,
            SemanticColorRole::Muted => self.muted,
            SemanticColorRole::Faint => self.faint,
            SemanticColorRole::Accent => self.accent,
            SemanticColorRole::AccentStrong => self.accent_strong,
            SemanticColorRole::AccentSoft => self.accent_soft,
            SemanticColorRole::AccentSoftHover => self.accent_soft_hover,
            SemanticColorRole::AccentSoftPressed => self.accent_soft_pressed,
            SemanticColorRole::AccentOnSoft => self.accent_on_soft,
            SemanticColorRole::AccentText => self.accent_text,
            SemanticColorRole::FocusSurface => self.focus_surface,
            SemanticColorRole::FocusBorder => self.focus_border,
            SemanticColorRole::FocusText => self.focus_text,
            SemanticColorRole::Highlight => self.highlight,
            SemanticColorRole::HighlightHover => self.highlight_hover,
            SemanticColorRole::HighlightPressed => self.highlight_pressed,
            SemanticColorRole::HighlightText => self.highlight_text,
            SemanticColorRole::Success => self.success,
            SemanticColorRole::Warning => self.warning,
            SemanticColorRole::WarningSoft => SemanticColor {
                a: opacity.resolve(StateLayer::WarningSoft),
                ..self.warning
            },
            SemanticColorRole::WarningSoftHover => SemanticColor {
                a: opacity.resolve(StateLayer::WarningSoftHover),
                ..self.warning
            },
            SemanticColorRole::WarningSoftPressed => SemanticColor {
                a: opacity.resolve(StateLayer::WarningSoftPressed),
                ..self.warning
            },
            SemanticColorRole::Danger => self.danger,
            SemanticColorRole::DangerSoftHover => SemanticColor {
                a: opacity.resolve(StateLayer::DangerSoftHover),
                ..self.danger
            },
            SemanticColorRole::DangerSoftPressed => SemanticColor {
                a: opacity.resolve(StateLayer::DangerSoftPressed),
                ..self.danger
            },
            SemanticColorRole::Titlebar => self.surface,
            // An effect token, not a palette field: the built-in value here,
            // the installed one through `StyleModelRef::color`.
            SemanticColorRole::OnMedia => MEDIA_FOREGROUND,
            SemanticColorRole::ModalScrim => MODAL_SCRIM,
            // 代码 token 角色默认值：Keyword/Function/Type 与 syntect
            // 基础层已有视觉档位对齐，避免开启语义高亮后反而褪色；
            // Builtin 在 syntect 无对应档位（现状不着色），accent 属
            // 语义层的增强；结构性角色里 Variable 用正文前景（变量
            // 本就是主体文本），Parameter/Const/Texture/Property 从
            // Muted 系保守起步。主题层经派生入口覆盖对应基础色即
            // 生效（如覆盖 accent 同时改 Keyword/Function/Builtin）。
            SemanticColorRole::Keyword => self.accent_strong,
            SemanticColorRole::Function => self.accent,
            SemanticColorRole::Builtin => self.accent,
            SemanticColorRole::Type => self.accent_on_soft,
            SemanticColorRole::Variable => self.text,
            SemanticColorRole::Parameter => self.muted,
            SemanticColorRole::Const => self.muted,
            SemanticColorRole::Texture => self.muted,
            SemanticColorRole::Property => self.muted,
        }
    }
}

/// A subtree's own values for some theme colour roles (Issue #104, its first
/// cut: colours only). Set on a node through `NodeStyle::color_overrides`, it
/// answers for that node and every descendant: each role named here resolves
/// to this colour instead of the installed theme's. A nested override wins
/// over an outer one role by role; a role nobody names stays the theme's.
///
/// Typed and small on purpose: a handful of `(role, colour)` pairs, never a
/// string map and never a copy of the whole palette.
///
/// Roles the palette derives from another one -- the `*Soft*` warning and
/// danger washes and the code-token roles -- follow their base role: naming
/// `Warning` moves `WarningSoft` with it. Naming a derived role itself has no
/// effect.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColorOverrides {
    entries: Vec<(SemanticColorRole, SemanticColor)>,
}

impl ColorOverrides {
    /// No overrides: every role is the theme's.
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// This set with `role` resolving to `color`.
    #[must_use]
    pub fn with(mut self, role: SemanticColorRole, color: SemanticColor) -> Self {
        self.set(role, color);
        self
    }

    /// Make `role` resolve to `color`, replacing what this set said of it.
    pub fn set(&mut self, role: SemanticColorRole, color: SemanticColor) {
        match self.entries.iter_mut().find(|(named, _)| *named == role) {
            Some(entry) => entry.1 = color,
            None => self.entries.push((role, color)),
        }
    }

    /// The colour this set gives `role`, if it names it.
    pub fn get(&self, role: SemanticColorRole) -> Option<SemanticColor> {
        self.entries
            .iter()
            .find(|(named, _)| *named == role)
            .map(|(_, color)| *color)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Every role this set names, in the order first named.
    pub fn iter(&self) -> impl Iterator<Item = (SemanticColorRole, SemanticColor)> + '_ {
        self.entries.iter().copied()
    }

    /// `outer` with this set written over it: what a nested scope resolves to.
    #[must_use]
    pub fn over(&self, outer: &Self) -> Self {
        let mut merged = outer.clone();
        for (role, color) in self.iter() {
            merged.set(role, color);
        }
        merged
    }

    /// Build subtree colour overrides that tint accent controls (`Accent`,
    /// `AccentStrong`, `AccentOnSoft`) and soft selection washes (`Selected`,
    /// `SelectedHover`, `SelectedPressed`) from one `(solid, soft, ink)` triple
    /// in `appearance`, leaving focus roles (`FocusBorder`, `FocusSurface`,
    /// `FocusText`) untouched so keyboard focus stays uniform across the app.
    pub fn accent_tint(
        solid: SemanticColor,
        soft: SemanticColor,
        ink: SemanticColor,
        appearance: ThemeAppearance,
    ) -> Self {
        let dark = matches!(appearance, ThemeAppearance::Dark);
        let white = SemanticColor::rgba(1.0, 1.0, 1.0, 1.0);
        let black = SemanticColor::rgba(0.0, 0.0, 0.0, 1.0);
        let strong = if dark {
            solid.mix(white, 0.16)
        } else {
            solid.mix(black, 0.14)
        };
        let soft_hover = if dark {
            soft.mix(solid, 0.10)
        } else {
            soft.mix(solid, 0.08)
        };
        let soft_pressed = if dark {
            soft.mix(black, 0.16)
        } else {
            soft.mix(solid, 0.15)
        };
        Self::new()
            .with(SemanticColorRole::Accent, solid)
            .with(SemanticColorRole::AccentStrong, strong)
            .with(SemanticColorRole::AccentOnSoft, ink)
            .with(SemanticColorRole::Selected, soft)
            .with(SemanticColorRole::SelectedHover, soft_hover)
            .with(SemanticColorRole::SelectedPressed, soft_pressed)
    }
}

impl SemanticPalette {
    /// Set the field `role` reads. `false` for a role the palette derives
    /// rather than stores, which this leaves alone.
    pub fn set(&mut self, role: SemanticColorRole, color: SemanticColor) -> bool {
        let field = match role {
            SemanticColorRole::Background => &mut self.background,
            SemanticColorRole::Surface => &mut self.surface,
            SemanticColorRole::Subtle => &mut self.subtle,
            SemanticColorRole::Raised => &mut self.raised,
            SemanticColorRole::Header => &mut self.header,
            SemanticColorRole::Hover => &mut self.hover,
            SemanticColorRole::Active => &mut self.active,
            SemanticColorRole::Selected => &mut self.selected,
            SemanticColorRole::SelectedHover => &mut self.selected_hover,
            SemanticColorRole::SelectedPressed => &mut self.selected_pressed,
            SemanticColorRole::Border => &mut self.border,
            SemanticColorRole::BorderSoft => &mut self.border_soft,
            SemanticColorRole::BorderStrong => &mut self.border_strong,
            SemanticColorRole::Text => &mut self.text,
            SemanticColorRole::Muted => &mut self.muted,
            SemanticColorRole::Faint => &mut self.faint,
            SemanticColorRole::Accent => &mut self.accent,
            SemanticColorRole::AccentStrong => &mut self.accent_strong,
            SemanticColorRole::AccentSoft => &mut self.accent_soft,
            SemanticColorRole::AccentSoftHover => &mut self.accent_soft_hover,
            SemanticColorRole::AccentSoftPressed => &mut self.accent_soft_pressed,
            SemanticColorRole::AccentOnSoft => &mut self.accent_on_soft,
            SemanticColorRole::AccentText => &mut self.accent_text,
            SemanticColorRole::FocusSurface => &mut self.focus_surface,
            SemanticColorRole::FocusBorder => &mut self.focus_border,
            SemanticColorRole::FocusText => &mut self.focus_text,
            SemanticColorRole::Highlight => &mut self.highlight,
            SemanticColorRole::HighlightHover => &mut self.highlight_hover,
            SemanticColorRole::HighlightPressed => &mut self.highlight_pressed,
            SemanticColorRole::HighlightText => &mut self.highlight_text,
            SemanticColorRole::Success => &mut self.success,
            SemanticColorRole::Warning => &mut self.warning,
            SemanticColorRole::Danger => &mut self.danger,
            _ => return false,
        };
        *field = color;
        true
    }
}

/// Index of Style Model pieces that already live in this crate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StyleModelRef {
    pub theme_appearance: ThemeAppearance,
    pub metrics: ThemeMetrics,
    pub palette: SemanticPalette,
    pub titlebar: SemanticColor,
    /// [`SemanticColorRole::OnMedia`]: the theme's on-media foreground.
    pub on_media: SemanticColor,
    /// [`SemanticColorRole::ModalScrim`]: the theme's modal backdrop scrim.
    pub modal_scrim: SemanticColor,
    /// State-layer alphas for the derived soft roles. Small on purpose: this
    /// struct is the per-node read handle, and Issue #101 §1.5 measured what
    /// putting a large value on a read path costs.
    pub opacity: OpacityTokens,
}

impl StyleModelRef {
    pub const fn new(theme_mode: ThemeAppearance) -> Self {
        let palette = SemanticPalette::for_appearance(theme_mode);
        Self {
            theme_appearance: match theme_mode {
                ThemeAppearance::Light => ThemeAppearance::Light,
                ThemeAppearance::Dark => ThemeAppearance::Dark,
                ThemeAppearance::Custom => ThemeAppearance::Custom,
            },
            metrics: UI_METRICS,
            titlebar: palette.surface,
            on_media: MEDIA_FOREGROUND,
            modal_scrim: MODAL_SCRIM,
            palette,
            opacity: OpacityTokens::for_appearance(theme_mode),
        }
    }

    pub const fn with_tokens(
        theme_appearance: ThemeAppearance,
        metrics: ThemeMetrics,
        palette: SemanticPalette,
        titlebar: SemanticColor,
        opacity: OpacityTokens,
    ) -> Self {
        Self {
            theme_appearance,
            metrics,
            palette,
            titlebar,
            on_media: MEDIA_FOREGROUND,
            modal_scrim: MODAL_SCRIM,
            opacity,
        }
    }

    /// The installed on-media foreground ([`SemanticColorRole::OnMedia`]).
    pub const fn with_on_media(mut self, on_media: SemanticColor) -> Self {
        self.on_media = on_media;
        self
    }

    /// The installed modal backdrop scrim ([`SemanticColorRole::ModalScrim`]).
    pub const fn with_modal_scrim(mut self, modal_scrim: SemanticColor) -> Self {
        self.modal_scrim = modal_scrim;
        self
    }

    pub const fn color(self, role: SemanticColorRole) -> SemanticColor {
        match role {
            SemanticColorRole::Titlebar => self.titlebar,
            SemanticColorRole::OnMedia => self.on_media,
            SemanticColorRole::ModalScrim => self.modal_scrim,
            other => self.palette.get_in(other, self.opacity),
        }
    }

    /// This model with `overrides` written over its colours: what a node
    /// under a colour scope reads every role from.
    #[must_use]
    pub fn with_color_overrides(mut self, overrides: &ColorOverrides) -> Self {
        for (role, color) in overrides.iter() {
            match role {
                SemanticColorRole::Titlebar => self.titlebar = color,
                SemanticColorRole::OnMedia => self.on_media = color,
                SemanticColorRole::ModalScrim => self.modal_scrim = color,
                other => {
                    self.palette.set(other, color);
                }
            }
        }
        self
    }

    pub const fn base_text_size(self) -> f32 {
        let _ = self;
        UI_BASE_TEXT_SIZE
    }

    pub fn is_dark_appearance(self) -> bool {
        match self.theme_appearance {
            ThemeAppearance::Light => false,
            ThemeAppearance::Dark => true,
            ThemeAppearance::Custom => {
                let bg = self.palette.background;
                0.2126 * bg.r + 0.7152 * bg.g + 0.0722 * bg.b < 0.5
            }
        }
    }
}

impl Default for StyleModelRef {
    fn default() -> Self {
        Self::new(ThemeAppearance::default())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ColorOverrides, OpacityTokens, PAIR_PAGE_SIZE, PaintColor, SemanticColor,
        SemanticColorRole, SemanticPalette, StyleModelRef, intern_theme_color_pair, oklch_to_srgb,
        srgb_to_oklch,
    };
    use crate::theme::ThemeAppearance;

    /// More pairs than one page holds, so at least one new page is published
    /// mid-run; every reference reads back its own pair, and interning the
    /// same pair again returns the same reference.
    #[test]
    fn theme_color_pairs_resolve_across_page_boundaries() {
        let pair = |i: usize| {
            let v = i as f32 / 4096.0;
            (
                PaintColor::srgb([v, 0.25, 0.5, 1.0]),
                PaintColor::srgb([0.75, v, 0.125, 1.0]),
            )
        };
        let count = PAIR_PAGE_SIZE * 2 + 3;
        let refs: Vec<_> = (0..count)
            .map(|i| {
                let (light, dark) = pair(i);
                intern_theme_color_pair(light, dark)
            })
            .collect();
        for (i, r) in refs.iter().enumerate() {
            assert_eq!(r.pair(), pair(i));
            let (light, dark) = pair(i);
            assert_eq!(intern_theme_color_pair(light, dark), *r);
        }
    }

    /// `Highlight` is opt-in: a built-in theme that never names it must look
    /// exactly as it did before the role existed, so it resolves to the accent
    /// family. A theme that does set it gets its own values back, and the token
    /// names reach it.
    #[test]
    fn highlight_defaults_to_the_accent_pair_and_round_trips() {
        for mode in [ThemeAppearance::Light, ThemeAppearance::Dark] {
            let palette = SemanticPalette::for_appearance(mode);
            let opacity = OpacityTokens::for_appearance(mode);
            assert_eq!(
                palette.get_in(SemanticColorRole::Highlight, opacity),
                palette.accent
            );
            assert_eq!(
                palette.get_in(SemanticColorRole::HighlightHover, opacity),
                palette.accent_strong
            );
            assert_eq!(
                palette.get_in(SemanticColorRole::HighlightText, opacity),
                palette.accent_text
            );
            let yellow = SemanticColor::rgb8(255, 214, 64);
            let custom = SemanticPalette {
                highlight: yellow,
                ..palette
            };
            assert_eq!(custom.get_in(SemanticColorRole::Highlight, opacity), yellow);
        }
        assert_eq!(
            SemanticColorRole::from_token_name("highlight"),
            Some(SemanticColorRole::Highlight)
        );
        assert_eq!(
            SemanticColorRole::from_token_name("on-highlight"),
            Some(SemanticColorRole::HighlightText)
        );
    }

    #[test]
    fn semantic_color_rgb8_normalizes() {
        let c = SemanticColor::rgb8(255, 0, 128);
        assert!((c.r - 1.0).abs() < f32::EPSILON);
        assert_eq!(c.g, 0.0);
        assert!((c.b - 128.0 / 255.0).abs() < 1e-6);
        assert_eq!(c.a, 1.0);
    }

    #[test]
    #[allow(clippy::excessive_precision)]
    fn paint_color_conversions_stay_within_numeric_tolerance() {
        let red = PaintColor::Oklch {
            l: 0.62795536,
            c: 0.2576833,
            h: Some(29.2339),
            alpha: 0.5,
        };
        let (linear, alpha) = red.to_linear_sc_rgb();
        assert!((linear[0] - 1.0).abs() < 2.0e-4);
        assert!(linear[1].abs() < 2.0e-4);
        assert!(linear[2].abs() < 2.0e-4);
        assert!((alpha - 0.5).abs() < 1.0e-6);

        let hsv = PaintColor::Hsv {
            h: -240.0,
            s: 1.0,
            v: 0.5,
            alpha: 0.75,
        };
        let srgb = hsv.to_srgb();
        assert!(srgb[0].abs() < 1.0e-6);
        assert!((srgb[1] - 0.5).abs() < 1.0e-6);
        assert!(srgb[2].abs() < 1.0e-6);
        assert!((srgb[3] - 0.75).abs() < 1.0e-6);

        let extended = PaintColor::LinearScRgb {
            channels: [1.25, -0.125, 0.25],
            alpha: 0.7,
        };
        assert_eq!(extended.to_linear_sc_rgb(), ([1.25, -0.125, 0.25], 0.7));
    }

    #[test]
    fn style_model_ref_defaults_to_shared_metrics() {
        let model = StyleModelRef::new(ThemeAppearance::Light);
        assert_eq!(model.metrics.radius_md, 10.0);
        assert_eq!(model.base_text_size(), 13.0);
        assert_eq!(model.palette.accent, SemanticPalette::light().accent);
    }

    #[test]
    fn built_in_palettes_raise_cards_onto_the_surface_until_a_theme_names_it() {
        fn channel(value: f32) -> f64 {
            let value = f64::from(value);
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        }
        fn luminance(color: SemanticColor) -> f64 {
            0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
        }
        for palette in [SemanticPalette::dark(), SemanticPalette::light()] {
            let raised_role = palette.get_in(SemanticColorRole::Raised, OpacityTokens::DARK);
            assert_eq!(raised_role, palette.raised);
            assert!(
                luminance(raised_role) > luminance(palette.surface),
                "built-in palette must lift raised above surface"
            );
        }
        for palette in [
            SemanticPalette::high_contrast(),
            SemanticPalette::high_contrast_light(),
        ] {
            assert_eq!(
                palette.get_in(SemanticColorRole::Raised, OpacityTokens::DARK),
                palette.surface
            );
        }
        let raised = SemanticColor::rgb8(1, 2, 3);
        let palette = SemanticPalette {
            raised,
            ..SemanticPalette::dark()
        };
        assert_eq!(
            palette.get_in(SemanticColorRole::Raised, OpacityTokens::DARK),
            raised
        );
        assert_eq!(
            SemanticColorRole::from_token_name("raised"),
            Some(SemanticColorRole::Raised)
        );
    }

    #[test]
    fn built_in_palettes_band_headers_in_the_subtle_surface_until_a_theme_names_it() {
        for palette in [
            SemanticPalette::dark(),
            SemanticPalette::light(),
            SemanticPalette::high_contrast(),
            SemanticPalette::high_contrast_light(),
        ] {
            assert_eq!(
                palette.get_in(SemanticColorRole::Header, OpacityTokens::DARK),
                palette.subtle
            );
        }
        let header = SemanticColor::rgb8(4, 5, 6);
        let palette = SemanticPalette {
            header,
            ..SemanticPalette::dark()
        };
        assert_eq!(
            palette.get_in(SemanticColorRole::Header, OpacityTokens::DARK),
            header
        );
        assert_eq!(
            SemanticColorRole::from_token_name("header"),
            Some(SemanticColorRole::Header)
        );
    }

    #[test]
    fn style_model_ref_titlebar_stays_independent_of_surface_alpha() {
        let mut palette = SemanticPalette::dark();
        palette.surface.a = 0.5;
        let mut titlebar = palette.surface;
        titlebar.a = 1.0;
        let model = StyleModelRef::with_tokens(
            ThemeAppearance::Dark,
            crate::UI_METRICS,
            palette,
            titlebar,
            OpacityTokens::DARK,
        );
        assert!((model.color(SemanticColorRole::Surface).a - 0.5).abs() < f32::EPSILON);
        assert!((model.color(SemanticColorRole::Titlebar).a - 1.0).abs() < f32::EPSILON);
        assert!(
            (model
                .palette
                .get_in(SemanticColorRole::Titlebar, OpacityTokens::DARK)
                .a
                - 0.5)
                .abs()
                < f32::EPSILON
        );
    }

    #[test]
    fn known_token_maps_to_role_hex_does_not() {
        assert_eq!(
            SemanticColorRole::from_token_name("accent"),
            Some(SemanticColorRole::Accent)
        );
        assert_eq!(SemanticColorRole::from_token_name("#e74c3c"), None);
        assert_eq!(SemanticColorRole::from_token_name("rgb(1,2,3)"), None);
        assert_eq!(
            SemanticColorRole::from_token_name("titlebar"),
            Some(SemanticColorRole::Titlebar)
        );
    }

    #[test]
    fn dark_palette_accent_matches_legacy_rgb() {
        let p = SemanticPalette::dark();
        assert!((p.accent.r - 123.0 / 255.0).abs() < 1e-5);
    }

    /// 代码 token 角色默认值：与 syntect 基础层档位对齐的四角色不褪色，
    /// 结构性新角色从 Muted/Faint 系起步；dark/light 同一套派生规则。
    #[test]
    fn code_token_roles_default_to_conservative_theme_colors() {
        for palette in [SemanticPalette::dark(), SemanticPalette::light()] {
            assert_eq!(
                palette.get_in(SemanticColorRole::Keyword, OpacityTokens::DARK),
                palette.accent_strong
            );
            assert_eq!(
                palette.get_in(SemanticColorRole::Function, OpacityTokens::DARK),
                palette.accent
            );
            assert_eq!(
                palette.get_in(SemanticColorRole::Builtin, OpacityTokens::DARK),
                palette.accent
            );
            assert_eq!(
                palette.get_in(SemanticColorRole::Type, OpacityTokens::DARK),
                palette.accent_on_soft
            );
            assert_eq!(
                palette.get_in(SemanticColorRole::Variable, OpacityTokens::DARK),
                palette.text
            );
            assert_eq!(
                palette.get_in(SemanticColorRole::Parameter, OpacityTokens::DARK),
                palette.muted
            );
            assert_eq!(
                palette.get_in(SemanticColorRole::Const, OpacityTokens::DARK),
                palette.muted
            );
            assert_eq!(
                palette.get_in(SemanticColorRole::Texture, OpacityTokens::DARK),
                palette.muted
            );
            assert_eq!(
                palette.get_in(SemanticColorRole::Property, OpacityTokens::DARK),
                palette.muted
            );
            assert_ne!(
                palette.get_in(SemanticColorRole::Keyword, OpacityTokens::DARK),
                palette.text
            );
        }
    }

    /// A list row's note and detail are its label at
    /// `OpacityTokens::secondary_text`, blended the way the painter blends:
    /// in linear light. That has to stay body-text readable (4.5:1) on every
    /// fill a resting, hovered or selected row takes, and still sit a clear
    /// step under the label. Focus is not here: it names its own secondary.
    #[test]
    fn row_secondary_text_stays_readable_in_linear_light() {
        fn linear(value: f32) -> f64 {
            let value = f64::from(value);
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        }
        fn over(top: SemanticColor, alpha: f32, bottom: [f64; 3]) -> [f64; 3] {
            let alpha = f64::from(top.a * alpha);
            [top.r, top.g, top.b]
                .map(linear)
                .into_iter()
                .zip(bottom)
                .map(|(top, bottom)| top * alpha + bottom * (1.0 - alpha))
                .collect::<Vec<_>>()
                .try_into()
                .unwrap()
        }
        fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
            let luminance = |c: [f64; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            let (a, b) = (luminance(a), luminance(b));
            let (hi, lo) = if a > b { (a, b) } else { (b, a) };
            (hi + 0.05) / (lo + 0.05)
        }

        for (mode, palette) in [
            (ThemeAppearance::Dark, SemanticPalette::dark()),
            (ThemeAppearance::Light, SemanticPalette::light()),
        ] {
            let step = OpacityTokens::for_appearance(mode).secondary_text;
            let page = over(palette.background, 1.0, [0.0; 3]);
            let card = over(palette.surface, 1.0, page);
            for (state, fill) in [
                ("resting", card),
                ("hovered", over(palette.hover, 1.0, card)),
                ("selected", over(palette.selected, 1.0, card)),
            ] {
                let detail = contrast(over(palette.text, step, fill), fill);
                let label = contrast(over(palette.text, 1.0, fill), fill);
                assert!(
                    detail >= 4.5,
                    "{mode:?} {state} row detail is {detail:.2}:1, under 4.5:1"
                );
                assert!(
                    label >= detail * 1.5,
                    "{mode:?} {state} row detail at {detail:.2}:1 is no step under its {label:.2}:1 label"
                );
            }
        }
    }

    /// WCAG 2.4.11 asks for 3:1 between a control's focused and unfocused
    /// appearance. The focus fill is the whole indicator — there is no ring to
    /// fall back on — so the ratio is a property of the token, and this holds
    /// the arithmetic instead of a comment claiming it.
    ///
    /// It is also why the two modes use different accent stops. Light mode
    /// cannot reach the step with `base` at any alpha; the assertion below
    /// fails if someone "unifies" the two.
    #[test]
    fn focus_surface_clears_the_wcag_step_in_both_modes() {
        fn channel(value: f32) -> f64 {
            let value = f64::from(value);
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        }
        fn luminance(color: SemanticColor) -> f64 {
            0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
        }
        fn over(top: SemanticColor, bottom: SemanticColor) -> SemanticColor {
            let a = top.a;
            SemanticColor::rgba(
                top.r * a + bottom.r * (1.0 - a),
                top.g * a + bottom.g * (1.0 - a),
                top.b * a + bottom.b * (1.0 - a),
                1.0,
            )
        }
        fn contrast(a: SemanticColor, b: SemanticColor) -> f64 {
            let (a, b) = (luminance(a), luminance(b));
            let (hi, lo) = if a > b { (a, b) } else { (b, a) };
            (hi + 0.05) / (lo + 0.05)
        }

        for (mode, palette) in [
            (ThemeAppearance::Dark, SemanticPalette::dark()),
            (ThemeAppearance::Light, SemanticPalette::light()),
        ] {
            let focused = over(palette.focus_surface, palette.background);
            let ratio = contrast(focused, palette.background);
            assert!(
                ratio >= 3.0,
                "{mode:?} focus surface is {ratio:.2}:1 against the resting background, \
                 below the 3:1 WCAG 2.4.11 asks between focused and unfocused"
            );
            let label = contrast(palette.focus_text, focused);
            let on_accent = contrast(palette.accent_text, palette.accent);
            assert!(
                on_accent >= 4.5,
                "{mode:?} accent_text is {on_accent:.2}:1 on accent, below 4.5:1"
            );
            assert!(
                label >= 4.5,
                "{mode:?} focus text is {label:.2}:1 on the focus surface, below 4.5:1"
            );
        }
    }

    #[test]
    fn built_in_palettes_keep_surface_hierarchy_and_wcag_contrast() {
        fn channel(value: f32) -> f64 {
            let value = f64::from(value);
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        }
        fn luminance(color: SemanticColor) -> f64 {
            0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
        }
        fn contrast(a: SemanticColor, b: SemanticColor) -> f64 {
            let (a, b) = (luminance(a), luminance(b));
            let (hi, lo) = if a > b { (a, b) } else { (b, a) };
            (hi + 0.05) / (lo + 0.05)
        }

        for (mode, p) in [
            (ThemeAppearance::Dark, SemanticPalette::dark()),
            (ThemeAppearance::Light, SemanticPalette::light()),
        ] {
            assert!(
                contrast(p.subtle, p.surface) >= 1.14,
                "{mode:?}: subtle vs surface = {:.2}",
                contrast(p.subtle, p.surface)
            );
            assert!(
                contrast(p.subtle, p.background) >= 1.24,
                "{mode:?}: subtle vs background = {:.2}",
                contrast(p.subtle, p.background)
            );
            assert!(
                contrast(p.raised, p.surface) >= 1.14,
                "{mode:?}: raised vs surface = {:.2}",
                contrast(p.raised, p.surface)
            );
            assert!(
                contrast(p.border, p.subtle) >= 1.75,
                "{mode:?}: border vs subtle = {:.2}",
                contrast(p.border, p.subtle)
            );
            assert!(
                contrast(p.border_strong, p.subtle) >= 3.0,
                "{mode:?}: border_strong vs subtle = {:.2}",
                contrast(p.border_strong, p.subtle)
            );
            assert!(
                contrast(p.faint, p.subtle) >= 4.5,
                "{mode:?}: faint vs subtle = {:.2}",
                contrast(p.faint, p.subtle)
            );
            assert!(
                contrast(p.faint, p.background) >= 3.0,
                "{mode:?}: faint vs background = {:.2}",
                contrast(p.faint, p.background)
            );
            for (bg_name, bg) in [
                ("subtle", p.subtle),
                ("surface", p.surface),
                ("background", p.background),
                ("hover", p.hover),
                ("active", p.active),
            ] {
                assert!(
                    contrast(p.text, bg) >= 4.5,
                    "{mode:?}: text vs {bg_name} = {:.2}",
                    contrast(p.text, bg)
                );
                assert!(
                    contrast(p.muted, bg) >= 4.5,
                    "{mode:?}: muted vs {bg_name} = {:.2}",
                    contrast(p.muted, bg)
                );
            }
            for (sel_name, bg) in [
                ("selected", p.selected),
                ("selected_hover", p.selected_hover),
                ("selected_pressed", p.selected_pressed),
            ] {
                assert!(
                    contrast(p.text, bg) >= 4.5,
                    "{mode:?}: text vs {sel_name} = {:.2}",
                    contrast(p.text, bg)
                );
                assert!(
                    contrast(p.accent_on_soft, bg) >= 4.5,
                    "{mode:?}: accent_on_soft vs {sel_name} = {:.2}",
                    contrast(p.accent_on_soft, bg)
                );
            }
            assert!(
                contrast(p.accent_text, p.accent) >= 4.5,
                "{mode:?}: accent_text vs accent = {:.2}",
                contrast(p.accent_text, p.accent)
            );
            assert!(
                contrast(p.accent_text, p.accent_strong) >= 4.5,
                "{mode:?}: accent_text vs accent_strong = {:.2}",
                contrast(p.accent_text, p.accent_strong)
            );
        }
    }

    #[test]
    fn semantic_color_mix_and_accent_tint_preserve_focus_roles() {
        let a = SemanticColor::rgba(0.0, 0.5, 1.0, 1.0);
        let b = SemanticColor::rgba(1.0, 0.5, 0.0, 0.0);
        assert_eq!(a.mix(b, -0.5), a);
        assert_eq!(a.mix(b, 1.5), b);
        assert_eq!(a.mix(b, 0.5), SemanticColor::rgba(0.5, 0.5, 0.5, 0.5));

        let solid = SemanticColor::rgb8(16, 116, 222);
        let soft = SemanticColor::rgb8(220, 238, 255);
        let ink = SemanticColor::rgb8(10, 80, 162);
        let light = ColorOverrides::accent_tint(solid, soft, ink, ThemeAppearance::Light);
        assert_eq!(light.get(SemanticColorRole::Accent), Some(solid));
        assert_eq!(light.get(SemanticColorRole::AccentOnSoft), Some(ink));
        assert_eq!(light.get(SemanticColorRole::Selected), Some(soft));
        assert!(light.get(SemanticColorRole::AccentStrong).is_some());
        assert!(light.get(SemanticColorRole::SelectedHover).is_some());
        assert!(light.get(SemanticColorRole::SelectedPressed).is_some());
        assert_eq!(light.get(SemanticColorRole::FocusBorder), None);
        assert_eq!(light.get(SemanticColorRole::FocusSurface), None);
        assert_eq!(light.get(SemanticColorRole::FocusText), None);

        let dark = ColorOverrides::accent_tint(solid, soft, ink, ThemeAppearance::Dark);
        assert!(
            dark.get(SemanticColorRole::AccentStrong).unwrap().r > solid.r,
            "dark accent_strong mixes toward white"
        );
        assert!(
            light.get(SemanticColorRole::AccentStrong).unwrap().r < solid.r,
            "light accent_strong mixes toward black"
        );

        let outer = ColorOverrides::new().with(SemanticColorRole::FocusBorder, ink);
        let merged = light.over(&outer);
        assert_eq!(merged.get(SemanticColorRole::FocusBorder), Some(ink));
        assert_eq!(merged.get(SemanticColorRole::Accent), Some(solid));
    }

    /// Forcing the high-contrast flag replaces a light or dark palette and
    /// keeps body text, the accent pair, selection and the focus fill at the
    /// contrast floors the accessibility contract asks for.
    #[test]
    fn high_contrast_replaces_the_palette_and_keeps_text_contrast() {
        fn channel(value: f32) -> f64 {
            let value = f64::from(value);
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        }
        fn luminance(color: SemanticColor) -> f64 {
            0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
        }
        fn contrast(a: SemanticColor, b: SemanticColor) -> f64 {
            let (a, b) = (luminance(a), luminance(b));
            let (hi, lo) = if a > b { (a, b) } else { (b, a) };
            (hi + 0.05) / (lo + 0.05)
        }

        assert_eq!(
            SemanticPalette::dark().for_system_contrast(true),
            SemanticPalette::high_contrast()
        );
        assert_eq!(
            SemanticPalette::light().for_system_contrast(true),
            SemanticPalette::high_contrast_light()
        );
        assert_eq!(
            SemanticPalette::dark().for_system_contrast(false),
            SemanticPalette::dark()
        );

        for forced in [
            SemanticPalette::high_contrast(),
            SemanticPalette::high_contrast_light(),
        ] {
            assert_ne!(forced.surface, SemanticPalette::light().surface);
            assert_ne!(forced.surface, SemanticPalette::dark().surface);
            // A disabled or secondary label does not read as body text.
            assert_ne!(forced.muted, forced.text);
            assert_ne!(forced.faint, forced.muted);
            let pairs = [
                (forced.text, forced.surface, 4.5),
                (forced.text, forced.background, 4.5),
                (forced.muted, forced.surface, 4.5),
                (forced.faint, forced.surface, 4.5),
                (forced.accent_text, forced.accent, 4.5),
                (forced.text, forced.selected, 4.5),
                (forced.accent_on_soft, forced.selected, 4.5),
                (forced.accent_on_soft, forced.accent_soft, 4.5),
                (forced.focus_text, forced.focus_surface, 4.5),
                (forced.highlight_text, forced.highlight, 4.5),
                (forced.border, forced.surface, 3.0),
                (forced.focus_border, forced.surface, 3.0),
            ];
            for (fg, bg, floor) in pairs {
                let ratio = contrast(fg, bg);
                assert!(
                    ratio >= floor,
                    "high contrast {ratio:.2}:1 is below {floor}:1"
                );
            }
        }
    }

    #[test]
    fn extended_srgb_detection_distinguishes_in_gamut_wide_gamut_and_hdr_paint_colors() {
        let srgb_white = PaintColor::srgb([1.0, 1.0, 1.0, 1.0]);
        assert!(!srgb_white.is_extended_srgb());

        // OKLCH conversion of sRGB white has ~1e-6 float noise around 1.0; must not trigger extended promotion.
        let oklch_white = PaintColor::Oklch {
            l: 1.0,
            c: 0.0,
            h: None,
            alpha: 1.0,
        };
        assert!(!oklch_white.is_extended_srgb());

        // Wide-gamut OKLCH green has negative linear-scRGB red/blue channels.
        let wide_gamut = PaintColor::Oklch {
            l: 0.7,
            c: 0.35,
            h: Some(150.0),
            alpha: 1.0,
        };
        assert!(wide_gamut.is_extended_srgb());

        // Above-white HDR linear-scRGB triggers extended color detection.
        let hdr_highlight = PaintColor::LinearScRgb {
            channels: [2.0, 0.5, 0.0],
            alpha: 1.0,
        };
        assert!(hdr_highlight.is_extended_srgb());

        // Fully transparent colors are invisible and do not force float promotion.
        let transparent_hdr = PaintColor::LinearScRgb {
            channels: [4.0, 4.0, 4.0],
            alpha: 0.0,
        };
        assert!(!transparent_hdr.is_extended_srgb());

        let mut slots = crate::PaintColorSlots::default();
        assert!(!slots.has_extended_srgb());
        slots.selection_background = Some(wide_gamut);
        assert!(slots.has_extended_srgb());
    }

    #[test]
    fn oklch_round_trips_srgb() {
        for color in [
            [0.2, 0.4, 0.8, 1.0],
            [0.9, 0.3, 0.1, 1.0],
            [0.5, 0.5, 0.5, 1.0],
        ] {
            let [l, c, h] = srgb_to_oklch(color);
            let back = oklch_to_srgb(l, c, h);
            for i in 0..3 {
                assert!((back[i] - color[i]).abs() < 2e-3, "{color:?} -> {back:?}");
            }
        }
    }

    #[test]
    fn series_palette_starts_with_the_accent_and_stays_distinct() {
        for semantic in [SemanticPalette::dark(), SemanticPalette::light()] {
            let palette = semantic.series_palette();
            assert_eq!(palette[0], semantic.accent.as_rgba_array());
            for (i, a) in palette.iter().enumerate() {
                for b in &palette[i + 1..] {
                    let distance: f32 = (0..3).map(|k| (a[k] - b[k]).abs()).sum();
                    assert!(distance > 0.12, "{a:?} vs {b:?}");
                }
            }
        }
    }
}
