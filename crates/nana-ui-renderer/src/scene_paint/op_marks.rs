//! What the painter made of each visible operation when it last looked, so
//! that a frame looks again only at the ones the scene changed.
//!
//! [`span_cache`](super::span_cache) matches this frame's operations with
//! the ones it recorded by a fingerprint of all an operation draws. Taking
//! one means reading the primitive, its clips and its groups, for every
//! primitive in view. The scene says without any of that which primitives
//! draw as they did ([`DrawStamp`]), so the fingerprints are kept here from
//! frame to frame beside the stamp each was taken at, and only one whose
//! stamp is another is taken again.
//!
//! While the page shows the same operations not even the stamps are read:
//! the scene says which became another ([`UiScene::draws_changed`]), and the
//! marks of those are looked up.
//!
//! In a debug build every fingerprint that is kept is taken again too, and
//! compared: the scene's stamps are a claim, and this is where the painter
//! would draw a stale frame if they were wrong.

use nana_ui_scene::{
    DrawCursor, DrawStamp, PrimitiveHandle, RenderOperation, ScenePrimitiveKind, UiScene,
    VisibleDraws,
};

use super::span_cache::{OpFingerprint, fingerprint_operation};
use crate::scene_gpu::SceneGpuRendererRegistry;

/// Beside a fingerprint: where its primitive is held, the stamp it had, and
/// what the bucket it goes into needs to know.
#[derive(Clone, Copy)]
pub(super) struct OpMark {
    handle: PrimitiveHandle,
    /// `None` if nothing says that the fingerprint still holds next frame.
    stamp: Option<DrawStamp>,
    /// Which of the frame's operations it is.
    pub(super) operation: usize,
    pub(super) has_text: bool,
    pub(super) has_inline_gpu: bool,
    pub(super) is_volatile: bool,
}

const NOWHERE: u32 = u32::MAX;

/// The visible operations of the last frame that was partitioned.
#[derive(Default)]
pub(super) struct OpMarks {
    marks: Vec<OpMark>,
    fps: Vec<OpFingerprint>,
    /// By [`PrimitiveHandle::index`], which of `marks` is the primitive's.
    places: Vec<u32>,
    /// Whether `places` is of `marks` as they are.
    placed: bool,
    /// The [`VisibleDraws::version`] the marks are of, one for each; zero if
    /// some of them draw nothing and have none.
    version: u64,
    /// How far the scene's changes were read when they were.
    cursor: Option<DrawCursor>,
    changed: Vec<PrimitiveHandle>,
    /// The marks without a stamp, which are looked at every time.
    unstamped: Vec<u32>,
    /// The marks the last refresh took again, in order, if it knew them.
    touched: Vec<u32>,
    spare_marks: Vec<OpMark>,
    spare_fps: Vec<OpFingerprint>,
    /// How many fingerprints the last refresh took.
    #[cfg(test)]
    pub(super) taken: usize,
}

/// What a refresh did to the marks.
pub(super) enum Refreshed {
    /// Nothing but [`OpMarks::touched`] is another than before, and those cut
    /// the page into the same buckets.
    Touched,
    /// The marks are to be cut into buckets again.
    Whole,
}

struct Taken {
    fp: OpFingerprint,
    mark: OpMark,
}

fn take(
    scene: &UiScene,
    operation: (usize, &RenderOperation),
    handle: PrimitiveHandle,
    stamp: Option<DrawStamp>,
    gpu_renderers: Option<&SceneGpuRendererRegistry>,
) -> Option<Taken> {
    let (at, operation) = operation;
    let primitive = scene.draw_primitive_at(handle)?;
    let (fp, has_text, has_inline_gpu, is_volatile) =
        fingerprint_operation(operation, &primitive, scene, gpu_renderers);
    // A custom renderer answers for itself what it would draw.
    let asks_renderer = matches!(primitive.primitive.kind, ScenePrimitiveKind::Custom { .. });
    Some(Taken {
        fp,
        mark: OpMark {
            handle,
            stamp: stamp.filter(|_| !is_volatile && !asks_renderer),
            operation: at,
            has_text,
            has_inline_gpu,
            is_volatile,
        },
    })
}

impl OpMarks {
    /// The fingerprint of each operation that draws something, in order.
    pub(super) fn fingerprints(&self) -> &[OpFingerprint] {
        &self.fps
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&OpMark, &OpFingerprint)> {
        self.marks.iter().zip(&self.fps)
    }

    pub(super) fn touched(&self) -> &[u32] {
        &self.touched
    }

    /// Brings the marks to what `draws` of `scene` are.
    pub(super) fn refresh(
        &mut self,
        scene: &UiScene,
        draws: &VisibleDraws,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) -> Refreshed {
        #[cfg(test)]
        {
            self.taken = 0;
        }
        let (operations, handles) = (draws.operations(), draws.handles());
        let told = scene.draws_changed(&mut self.cursor, &mut self.changed);
        self.touched.clear();
        if told
            && self.version != 0
            && self.version == draws.version()
            && let Some(refreshed) = self.refresh_touched(scene, operations, gpu_renderers)
        {
            #[cfg(debug_assertions)]
            self.audit(scene, operations, gpu_renderers);
            return refreshed;
        }
        let same_places = self.marks.len() == handles.len()
            && self
                .marks
                .iter()
                .zip(handles)
                .all(|(mark, handle)| mark.handle == *handle);
        if !(same_places && self.refresh_in_place(scene, operations, gpu_renderers)) {
            self.refresh_moved(scene, operations, handles, gpu_renderers);
        }
        self.placed = false;
        self.version = if self.marks.len() == handles.len() {
            draws.version()
        } else {
            0
        };
        self.list_unstamped();
        #[cfg(debug_assertions)]
        self.audit(scene, operations, gpu_renderers);
        Refreshed::Whole
    }

    /// Takes again what the scene says changed. `None` if that is no small
    /// part of the page, or one of them turned out to draw nothing.
    fn refresh_touched(
        &mut self,
        scene: &UiScene,
        operations: &[RenderOperation],
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) -> Option<Refreshed> {
        if (self.changed.len() + self.unstamped.len()) * 4 > self.marks.len() {
            return None;
        }
        if !self.placed {
            self.place(scene);
        }
        self.touched.extend_from_slice(&self.unstamped);
        self.touched.extend(
            self.changed
                .iter()
                .filter_map(|handle| self.places.get(handle.index()).copied())
                .filter(|&at| at != NOWHERE),
        );
        self.touched.sort_unstable();
        self.touched.dedup();
        let mut stamps = scene.draw_stamps();
        let mut refreshed = Refreshed::Touched;
        let mut restamped = false;
        for &at in &self.touched {
            let at = at as usize;
            let was = self.marks[at];
            let stamp = stamps.get(was.handle);
            if stamp.is_some() && stamp == was.stamp {
                continue;
            }
            let operation = (at, &operations[at]);
            let taken = take(scene, operation, was.handle, stamp, gpu_renderers)?;
            #[cfg(test)]
            {
                self.taken += 1;
            }
            restamped |= taken.mark.stamp.is_none() != was.stamp.is_none();
            let cuts = |mark: &OpMark| (mark.has_text, mark.has_inline_gpu, mark.is_volatile);
            if cuts(&taken.mark) != cuts(&was) || taken.fp.node != self.fps[at].node {
                refreshed = Refreshed::Whole;
            }
            self.marks[at] = taken.mark;
            self.fps[at] = taken.fp;
        }
        if restamped {
            self.list_unstamped();
        }
        Some(refreshed)
    }

    fn list_unstamped(&mut self) {
        self.unstamped.clear();
        self.unstamped.extend(
            (0..)
                .zip(&self.marks)
                .filter(|(_, mark)| mark.stamp.is_none())
                .map(|(at, _)| at),
        );
    }

    fn place(&mut self, scene: &UiScene) {
        self.places.clear();
        self.places.resize(scene.primitive_places(), NOWHERE);
        for (at, mark) in self.marks.iter().enumerate() {
            // The scene may hold fewer primitives than it did.
            if let Some(place) = self.places.get_mut(mark.handle.index()) {
                *place = at as u32;
            }
        }
        self.placed = true;
    }

    /// The same primitives in the same order. `false` if one of them turned
    /// out to draw nothing, and the marks are no longer one for each.
    fn refresh_in_place(
        &mut self,
        scene: &UiScene,
        operations: &[RenderOperation],
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) -> bool {
        let mut stamps = scene.draw_stamps();
        for (at, mark) in self.marks.iter_mut().enumerate() {
            let stamp = stamps.get(mark.handle);
            if stamp.is_some() && stamp == mark.stamp {
                continue;
            }
            let operation = (at, &operations[at]);
            let Some(taken) = take(scene, operation, mark.handle, stamp, gpu_renderers) else {
                return false;
            };
            *mark = taken.mark;
            self.fps[at] = taken.fp;
            #[cfg(test)]
            {
                self.taken += 1;
            }
        }
        true
    }

    fn refresh_moved(
        &mut self,
        scene: &UiScene,
        operations: &[RenderOperation],
        handles: &[PrimitiveHandle],
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) {
        self.place(scene);
        std::mem::swap(&mut self.marks, &mut self.spare_marks);
        std::mem::swap(&mut self.fps, &mut self.spare_fps);
        self.marks.clear();
        self.fps.clear();
        self.marks.reserve(handles.len());
        self.fps.reserve(handles.len());
        let mut stamps = scene.draw_stamps();
        for (at, (operation, &handle)) in operations.iter().zip(handles).enumerate() {
            let stamp = stamps.get(handle);
            let was = self.places[handle.index()];
            if stamp.is_some() && was != NOWHERE && self.spare_marks[was as usize].stamp == stamp {
                self.marks.push(OpMark {
                    operation: at,
                    ..self.spare_marks[was as usize]
                });
                self.fps.push(self.spare_fps[was as usize].clone());
                continue;
            }
            if let Some(taken) = take(scene, (at, operation), handle, stamp, gpu_renderers) {
                self.marks.push(taken.mark);
                self.fps.push(taken.fp);
                #[cfg(test)]
                {
                    self.taken += 1;
                }
            }
        }
        // Clips and groups are shared with the scene: not held for longer.
        self.spare_fps.clear();
        self.spare_marks.clear();
    }

    #[cfg(debug_assertions)]
    fn audit(
        &self,
        scene: &UiScene,
        operations: &[RenderOperation],
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) {
        for (mark, fp) in self.iter() {
            let operation = &operations[mark.operation];
            let fresh = take(
                scene,
                (mark.operation, operation),
                mark.handle,
                None,
                gpu_renderers,
            )
            .expect("a marked operation draws");
            assert!(
                mark.is_volatile || fresh.fp.same(fp),
                "{operation:?} is stamped as it was and draws otherwise"
            );
            let node = fresh.fp.node;
            assert_eq!(
                (node, mark.has_text, mark.has_inline_gpu, mark.is_volatile),
                (
                    fp.node,
                    fresh.mark.has_text,
                    fresh.mark.has_inline_gpu,
                    fresh.mark.is_volatile
                ),
            );
        }
    }
}
