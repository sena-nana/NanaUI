//! What a surface's kept pixels show, so a later frame can ask what has
//! changed since.
//!
//! The painter's pixels outlive a frame in two kinds of place: its own
//! retained dest, and a target that keeps what was painted onto it, such as
//! a flip-model backbuffer handed back a few presents later. Either is a
//! base to repaint only the changes onto, and either is described the same
//! way: by the [`SurfaceCursor`] of the frame that was painted there.
//!
//! Nothing accumulates per surface. The scene and each host texture slot
//! keep their own damage histories; a cursor is a position in all of them,
//! and what changed since is read from them when a frame asks. A surface
//! painted three frames ago and one painted last frame are the same case
//! with different cursors.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use nana_ui_runtime::TextureSlotName;

use super::ScenePresentationParameters;
use super::frame_key::{FrameKey, ResourceVersion};

/// A fresh value for a target's pixel lineage; see
/// [`SurfaceCursor::continues_into`]. Unique across targets, so a cursor
/// never matches a target rebuilt under the same id.
pub(super) fn next_lineage() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Which kind of surface a cursor is asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SurfaceKind {
    /// The painter's retained dest. Its pixels are stored before the
    /// presentation parameters apply, so it stays a base across a change of
    /// them.
    Dest,
    /// A target the dest was blitted onto, or that was painted directly:
    /// its pixels have the parameters in them.
    Target,
}

/// The frame a surface was painted with.
struct PaintedFrame {
    key: FrameKey,
    resources: ResourceVersion,
    /// Each host texture slot's damage revision, read before the frame
    /// sampled any of them: a producer that publishes while the frame is
    /// painted is then seen as damage by the next one, never missed.
    slots: HashMap<TextureSlotName, u64>,
    /// The painting target's pixel lineage then.
    lineage: u64,
}

/// What a surface shows: the frame it was painted with and the presentation
/// parameters it was put there under. Cheap to clone and opaque outside the
/// painter, which hands one out for a target it painted and takes it back
/// when that target comes round again.
#[derive(Clone)]
pub(crate) struct SurfaceCursor {
    frame: Arc<PaintedFrame>,
    parameters: ScenePresentationParameters,
}

impl SurfaceCursor {
    pub(super) fn new(
        key: FrameKey,
        resources: ResourceVersion,
        slots: HashMap<TextureSlotName, u64>,
        lineage: u64,
        parameters: ScenePresentationParameters,
    ) -> Self {
        Self {
            frame: Arc::new(PaintedFrame {
                key,
                resources,
                slots,
                lineage,
            }),
            parameters,
        }
    }

    /// The same painted frame, put on a surface under `parameters`.
    pub(super) fn presented_under(&self, parameters: ScenePresentationParameters) -> Self {
        Self {
            frame: Arc::clone(&self.frame),
            parameters,
        }
    }

    /// The surface shows exactly what a paint of `key` would: the same
    /// content under the same configuration.
    pub(super) fn shows(&self, key: &FrameKey) -> bool {
        self.frame.key.same_content(key)
    }

    /// The surface is a base for `key`: it differs from that frame by no
    /// more than the scene's and the host textures' damage since this
    /// cursor. That takes the same scene stream under the same
    /// configuration, and nothing having cut the target's pixel lineage in
    /// between, as a reloaded image or a rebuilt target does without any
    /// damage to show for it. A target also needs its presentation
    /// parameters unchanged.
    ///
    /// The painter resources the surface's draws named have to stand where
    /// they stood as well. That one is caution rather than need: finished
    /// pixels do not move with the glyph atlas, and a reloaded image cuts
    /// the lineage. It costs a whole frame per surface after the atlas
    /// evicts, which is rare.
    pub(super) fn continues_into(
        &self,
        kind: SurfaceKind,
        key: &FrameKey,
        resources: ResourceVersion,
        lineage: u64,
        parameters: ScenePresentationParameters,
    ) -> bool {
        self.frame.key.same_stream(key)
            && self.frame.resources == resources
            && self.frame.lineage == lineage
            && (kind == SurfaceKind::Dest || self.parameters == parameters)
    }

    /// The frame `later` shows was painted onto pixels of the same line as
    /// this cursor's: a surface showing this one is told from `later` by
    /// damage. Whoever holds cursors for several surfaces asks this of two
    /// of them, to learn whether what brought one up to `later` covers what
    /// the other lacks of it.
    ///
    /// `later` has to be the cursor of a frame painted after this one's.
    /// Only the line is compared, not the positions on it, so the answer is
    /// the same with the two the other way round.
    #[cfg_attr(
        not(any(test, feature = "hosted")),
        allow(dead_code, reason = "only a host keeps cursors of several surfaces")
    )]
    pub(crate) fn leads_to(&self, later: &Self) -> bool {
        self.continues_into(
            SurfaceKind::Target,
            &later.frame.key,
            later.frame.resources,
            later.frame.lineage,
            later.parameters,
        )
    }

    /// The scene stream the surface shows, and where its damage history
    /// stood.
    pub(super) fn scene_position(&self) -> (u64, u64) {
        self.frame.key.scene.damage_position()
    }

    pub(super) fn slot_revisions(&self) -> &HashMap<TextureSlotName, u64> {
        &self.frame.slots
    }
}

#[cfg(test)]
impl SurfaceCursor {
    /// A cursor that carries `tag` and nothing else of interest, for code
    /// that only stores cursors.
    pub(crate) fn for_test(tag: u64) -> Self {
        Self::for_test_on(1, tag)
    }

    /// As [`Self::for_test`], of the scene stream `stream`: cursors of two
    /// streams are of two lines.
    pub(crate) fn for_test_on(stream: u64, tag: u64) -> Self {
        use super::frame_key::{SceneAt, SceneVersion, TargetConfig};
        use super::{AlphaEncoding, ScenePaintViewport, ScenePresentationProfile};
        let viewport = ScenePaintViewport {
            logical_size: [8.0, 8.0],
            physical_size: [8, 8],
            scale_factor: 1.0,
            scene_origin: [0.0, 0.0],
            target_origin: [0.0, 0.0],
            clear_color: [0.0, 0.0, 0.0, 1.0],
            clear: true,
        };
        Self::new(
            FrameKey {
                config: TargetConfig::new(
                    ScenePresentationProfile::sdr(nana_gpu::GpuTextureFormat::BGRA8_UNORM_SRGB),
                    viewport,
                    AlphaEncoding::Linear,
                    None,
                ),
                scene: SceneVersion {
                    stream,
                    at: SceneAt::Counted {
                        drawn: tag,
                        presented: 0,
                    },
                    damage_rev: 0,
                },
            },
            ResourceVersion {
                image: 0,
                text_placement: 0,
            },
            HashMap::new(),
            0,
            ScenePresentationParameters::default(),
        )
    }

    pub(crate) fn test_tag(&self) -> u64 {
        match self.frame.key.scene.at {
            super::frame_key::SceneAt::Counted { drawn, .. } => drawn,
            super::frame_key::SceneAt::Mark(_) => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(cursor: &SurfaceCursor) -> (FrameKey, ResourceVersion, u64) {
        (
            cursor.frame.key,
            cursor.frame.resources,
            cursor.frame.lineage,
        )
    }

    fn continues(cursor: &SurfaceCursor, kind: SurfaceKind, change: impl FnOnce(&mut Now)) -> bool {
        let (key, resources, lineage) = parts(cursor);
        let mut now = Now {
            key,
            resources,
            lineage,
            parameters: cursor.parameters,
        };
        change(&mut now);
        cursor.continues_into(kind, &now.key, now.resources, now.lineage, now.parameters)
    }

    struct Now {
        key: FrameKey,
        resources: ResourceVersion,
        lineage: u64,
        parameters: ScenePresentationParameters,
    }

    const KINDS: [SurfaceKind; 2] = [SurfaceKind::Dest, SurfaceKind::Target];

    fn drawn(drawn: u64, presented: u64) -> super::super::frame_key::SceneAt {
        super::super::frame_key::SceneAt::Counted { drawn, presented }
    }

    #[test]
    fn a_surface_is_a_base_for_later_frames_of_its_stream() {
        let cursor = SurfaceCursor::for_test(3);
        for kind in KINDS {
            assert!(continues(&cursor, kind, |_| {}));
            // The scene mutated in place: new content, more damage.
            assert!(continues(&cursor, kind, |now| {
                now.key.scene.at = drawn(4, 0);
                now.key.scene.damage_rev = 9;
            }));
        }
        assert!(cursor.shows(&parts(&cursor).0));
        let mut later = parts(&cursor).0;
        later.scene.at = drawn(4, 0);
        assert!(!cursor.shows(&later));
    }

    #[test]
    fn what_no_damage_describes_ends_a_surface_as_a_base() {
        let cursor = SurfaceCursor::for_test(3);
        for kind in KINDS {
            assert!(!continues(&cursor, kind, |now| now.key.scene.stream = 2));
            assert!(!continues(&cursor, kind, |now| {
                now.key.scene.at = drawn(3, 1)
            }));
            assert!(!continues(&cursor, kind, |now| {
                now.key.config.viewport.scene_origin = [0.0, 4.0]
            }));
            assert!(!continues(&cursor, kind, |now| now.resources.image = 1));
            assert!(!continues(&cursor, kind, |now| {
                now.resources.text_placement = 1
            }));
            assert!(!continues(&cursor, kind, |now| now.lineage = 1));
        }
    }

    #[test]
    fn presentation_parameters_are_in_a_targets_pixels_and_not_in_the_dests() {
        let cursor = SurfaceCursor::for_test(3);
        let brighter = |now: &mut Now| now.parameters.headroom += 1.0;
        assert!(continues(&cursor, SurfaceKind::Dest, brighter));
        assert!(!continues(&cursor, SurfaceKind::Target, brighter));

        // The same painted frame shown under other parameters is a base for
        // frames under those.
        let mut other = cursor.parameters;
        other.headroom += 1.0;
        let shown = cursor.presented_under(other);
        assert!(continues(&shown, SurfaceKind::Target, |_| {}));
        assert_eq!(shown.test_tag(), cursor.test_tag());
        assert_eq!(shown.scene_position(), cursor.scene_position());
    }

    #[test]
    fn one_cursor_leads_to_another_of_its_line_and_to_no_other() {
        let earlier = SurfaceCursor::for_test(3);
        assert!(earlier.leads_to(&SurfaceCursor::for_test(4)));
        assert!(earlier.leads_to(&earlier));
        assert!(!earlier.leads_to(&SurfaceCursor::for_test_on(2, 4)));
        // A surface is told from a later frame by damage only under the
        // presentation parameters its pixels were written with.
        let mut brighter = earlier.parameters;
        brighter.headroom += 1.0;
        assert!(!earlier.leads_to(&SurfaceCursor::for_test(4).presented_under(brighter)));
        let (key, resources, _) = parts(&earlier);
        let other_target =
            SurfaceCursor::new(key, resources, HashMap::new(), 9, earlier.parameters);
        assert!(!earlier.leads_to(&other_target));
    }

    #[test]
    fn lineages_are_never_handed_out_twice() {
        let first = next_lineage();
        let second = next_lineage();
        assert_ne!(first, second);
        assert_ne!(first, 0);
    }
}
