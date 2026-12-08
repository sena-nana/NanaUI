//! The one identity of what a paint shows, for every cache that asks whether
//! an earlier paint still stands.
//!
//! Three things decide a paint's pixels: how the target is set up
//! ([`TargetConfig`]), which scene content it shows ([`SceneVersion`]), and
//! which painter-owned resources its draws name ([`ResourceVersion`]). The
//! first two make a [`FrameKey`], fixed for the length of one paint. Resource
//! versions move while a batch is built — placing its glyphs can evict others
//! — so they are read where they are compared, not frozen with the key.
//!
//! No cache compares these field by field. Each asks one of the relations on
//! [`FrameKey`], which name what the answer permits.

use nana_ui_scene::UiScene;

use super::{AlphaEncoding, ScenePaintViewport, ScenePresentationProfile, SubpixelOrder};

/// How a target is set up to show a scene: everything that decides its
/// pixels apart from the scene's content.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct TargetConfig {
    pub(super) presentation: ScenePresentationProfile,
    pub(super) viewport: ScenePaintViewport,
    /// The scene's rect on the target in physical pixels; see [`dest_size`].
    pub(super) size: [u32; 2],
    pub(super) alpha: AlphaEncoding,
    pub(super) text_aa: Option<SubpixelOrder>,
}

impl TargetConfig {
    pub(super) fn new(
        presentation: ScenePresentationProfile,
        viewport: ScenePaintViewport,
        alpha: AlphaEncoding,
        text_aa: Option<SubpixelOrder>,
    ) -> Self {
        Self {
            presentation,
            viewport,
            size: dest_size(&viewport),
            alpha,
            text_aa,
        }
    }
}

/// The scale a viewport paints at: its own, or 1 when that is not a usable
/// number.
pub(super) fn paint_scale(viewport: &ScenePaintViewport) -> f32 {
    if viewport.scale_factor.is_finite() && viewport.scale_factor > 0.0 {
        viewport.scale_factor
    } else {
        1.0
    }
}

/// The physical size of the rect a viewport's scene is painted into, never
/// empty.
pub(super) fn dest_size(viewport: &ScenePaintViewport) -> [u32; 2] {
    let scale = f64::from(paint_scale(viewport));
    let raw_w = f64::from(viewport.logical_size[0]) * scale;
    let raw_h = f64::from(viewport.logical_size[1]) * scale;
    let mut w = if raw_w.is_finite() {
        raw_w.round().clamp(1.0, f64::from(u32::MAX)) as u32
    } else {
        1
    };
    let mut h = if raw_h.is_finite() {
        raw_h.round().clamp(1.0, f64::from(u32::MAX)) as u32
    } else {
        1
    };
    // Fractional DPI + content zoom divides `physical / scale / zoom` into
    // `f32` and multiplies back; snap sub-half-pixel drift back to exact
    // `physical_size` when painting at origin (0, 0).
    if viewport.target_origin == [0.0, 0.0] {
        if viewport.physical_size[0] > 0
            && (raw_w - f64::from(viewport.physical_size[0])).abs() <= 0.51
        {
            w = viewport.physical_size[0];
        }
        if viewport.physical_size[1] > 0
            && (raw_h - f64::from(viewport.physical_size[1])).abs() <= 0.51
        {
            h = viewport.physical_size[1];
        }
    }
    [w, h]
}

/// Which content of which scene: the counters a [`UiScene`] moves as it
/// changes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct SceneVersion {
    /// Kept across in-place mutation; new for a new or cloned scene.
    pub(super) stream: u64,
    /// New for every mutation that changes what is drawn.
    pub(super) instance: u64,
    /// New when presentation restarts in a way no damage describes.
    pub(super) presentation_epoch: u64,
    /// Where `stream`'s damage history stands.
    pub(super) damage_rev: u64,
}

impl SceneVersion {
    /// Where to ask the scene what has changed since this version: its
    /// stream, and the revision its damage history stood at.
    pub(super) fn damage_position(&self) -> (u64, u64) {
        (self.stream, self.damage_rev)
    }

    pub(super) fn of(scene: &UiScene) -> Self {
        Self {
            stream: scene.scene_stream_id(),
            instance: scene.instance_id(),
            presentation_epoch: scene.presentation_epoch(),
            damage_rev: scene.damage_revision(),
        }
    }
}

/// What one paint shows: a scene version under a target configuration.
#[derive(Clone, Copy)]
pub(super) struct FrameKey {
    pub(super) config: TargetConfig,
    pub(super) scene: SceneVersion,
}

impl FrameKey {
    pub(super) fn new(scene: &UiScene, config: TargetConfig) -> Self {
        Self {
            config,
            scene: SceneVersion::of(scene),
        }
    }

    /// The same content under the same configuration: a paint of `other`
    /// would draw what a paint of `self` drew, so its commands and its
    /// finished pixels can stand in.
    pub(super) fn same_content(&self, other: &Self) -> bool {
        self.config == other.config
            && self.scene.instance == other.scene.instance
            && self.scene.presentation_epoch == other.scene.presentation_epoch
    }

    /// The same scene stream under the same configuration: `other` differs
    /// from `self` by no more than the stream's damage between their
    /// revisions, so pixels kept from `self` are a base to repaint that
    /// damage onto.
    pub(super) fn same_stream(&self, other: &Self) -> bool {
        self.config == other.config
            && self.scene.stream == other.scene.stream
            && self.scene.presentation_epoch == other.scene.presentation_epoch
    }
}

/// Where the painter's own resources stand that a batch's draws name. A
/// batch, and anything derived from one, is only good at the version it was
/// built at.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ResourceVersion {
    /// `url(...)` textures: a changed one rebinds what a quad or mesh samples.
    pub(super) image: u64,
    /// Text instances name atlas rectangles. After the atlas has evicted or
    /// moved a glyph they would sample whatever now owns that rectangle.
    pub(super) text_placement: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewport(width: f32) -> ScenePaintViewport {
        ScenePaintViewport {
            logical_size: [width, 100.0],
            physical_size: [400, 300],
            scale_factor: 1.5,
            scene_origin: [0.0, 0.0],
            target_origin: [0.0, 0.0],
            clear_color: [0.0, 0.0, 0.0, 1.0],
            clear: true,
        }
    }

    fn key() -> FrameKey {
        FrameKey {
            config: TargetConfig::new(
                ScenePresentationProfile::sdr(nana_gpu::GpuTextureFormat::BGRA8_UNORM_SRGB),
                viewport(200.0),
                AlphaEncoding::Linear,
                None,
            ),
            scene: SceneVersion {
                stream: 7,
                instance: 40,
                presentation_epoch: 2,
                damage_rev: 9,
            },
        }
    }

    fn relations(a: &FrameKey, b: &FrameKey) -> [bool; 2] {
        [a.same_content(b), a.same_stream(b)]
    }

    #[test]
    fn the_dest_is_the_scaled_logical_rect_and_never_empty() {
        assert_eq!(dest_size(&viewport(200.0)), [300, 150]);
        assert_eq!(dest_size(&viewport(0.0)), [1, 150]);
        let mut unscaled = viewport(200.0);
        unscaled.scale_factor = f32::NAN;
        assert_eq!(paint_scale(&unscaled), 1.0);
        assert_eq!(dest_size(&unscaled), [200, 100]);
        assert_eq!(key().config.size, [300, 150]);
    }

    #[test]
    fn a_key_stands_in_every_relation_to_itself() {
        assert_eq!(relations(&key(), &key()), [true; 2]);
    }

    #[test]
    fn a_mutation_in_place_keeps_the_stream_and_nothing_else() {
        let mut later = key();
        later.scene.instance = 41;
        later.scene.damage_rev = 10;
        assert_eq!(relations(&key(), &later), [false, true]);
    }

    #[test]
    fn each_scene_counter_breaks_the_relations_that_read_it() {
        let mut other = key();
        other.scene.stream = 8;
        assert_eq!(relations(&key(), &other), [true, false]);
        let mut other = key();
        other.scene.instance = 41;
        assert_eq!(relations(&key(), &other), [false, true]);
        let mut other = key();
        // Where the damage history stands is a position in the stream, read
        // by whoever asks what changed since; it decides no relation.
        other.scene.damage_rev = 10;
        assert_eq!(relations(&key(), &other), [true, true]);
        let mut other = key();
        other.scene.presentation_epoch = 3;
        assert_eq!(relations(&key(), &other), [false; 2]);
    }

    #[test]
    fn any_change_of_configuration_breaks_every_relation() {
        let base = key();
        let mut changed = Vec::new();
        let mut other = base;
        other.config.alpha = AlphaEncoding::Gamma;
        changed.push(other);
        let mut other = base;
        other.config.text_aa = Some(SubpixelOrder::Rgb);
        changed.push(other);
        let mut other = base;
        other.config.viewport.scene_origin = [0.0, 4.0];
        changed.push(other);
        let mut other = base;
        other.config.size = [300, 151];
        changed.push(other);
        let mut other = base;
        other.config.presentation =
            ScenePresentationProfile::sdr(nana_gpu::GpuTextureFormat::RGBA8_UNORM_SRGB);
        changed.push(other);
        for other in &changed {
            assert_eq!(relations(&base, other), [false; 2]);
        }
    }

    #[test]
    fn dest_size_snaps_fractional_dpi_and_zoom_roundtrip_to_physical_size() {
        let phys = [1369_u32, 771_u32];
        let dpi = 1.5_f32;
        let zoom = 1.15_f32;
        let content_scale = dpi * zoom;
        let logical = [
            (phys[0] as f32 / dpi) / zoom,
            (phys[1] as f32 / dpi) / zoom,
        ];
        let vp = ScenePaintViewport {
            logical_size: logical,
            physical_size: phys,
            scale_factor: content_scale,
            scene_origin: [0.0, 0.0],
            target_origin: [0.0, 0.0],
            clear_color: [0.0, 0.0, 0.0, 1.0],
            clear: true,
        };
        assert_eq!(dest_size(&vp), phys);
    }
}
