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
//! In a debug build every fingerprint that is kept is taken again too, and
//! compared: the scene's stamps are a claim, and this is where the painter
//! would draw a stale frame if they were wrong.

use nana_ui_runtime::StableNodeId;
use nana_ui_scene::{
    DrawStamp, PrimitiveHandle, RenderOperation, ScenePrimitiveKind, UiScene, VisibleDraws,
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
    spare_marks: Vec<OpMark>,
    spare_fps: Vec<OpFingerprint>,
    /// How many fingerprints the last refresh took.
    #[cfg(test)]
    pub(super) taken: usize,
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

    /// Brings the marks to what `draws` of `scene` are.
    pub(super) fn refresh(
        &mut self,
        scene: &UiScene,
        draws: &VisibleDraws,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) {
        #[cfg(test)]
        {
            self.taken = 0;
        }
        let (operations, handles) = (draws.operations(), draws.handles());
        let same_places = self.marks.len() == handles.len()
            && self
                .marks
                .iter()
                .zip(handles)
                .all(|(mark, handle)| mark.handle == *handle);
        if !(same_places && self.refresh_in_place(scene, operations, gpu_renderers)) {
            self.refresh_moved(scene, operations, handles, gpu_renderers);
        }
        #[cfg(debug_assertions)]
        self.audit(scene, operations, gpu_renderers);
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
        self.places.clear();
        self.places.resize(scene.primitive_places(), NOWHERE);
        for (at, mark) in self.marks.iter().enumerate() {
            // The scene may hold fewer primitives than it did.
            if let Some(place) = self.places.get_mut(mark.handle.index()) {
                *place = at as u32;
            }
        }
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
            let node: StableNodeId = fresh.fp.node;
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
