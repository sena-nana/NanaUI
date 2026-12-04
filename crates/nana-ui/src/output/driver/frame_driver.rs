//! Shared presentation orchestration. Native presenters supply targets and
//! pacing; both native and windowless hosts use this target selection,
//! encoding and submission settlement authority.

use std::collections::HashMap;

use nana_gpu::{FrameContext, GpuContext, GpuRenderTarget, GpuSubmission, GpuTexture};
use nana_ui_platform::SharedFetchHost;
use nana_ui_scene::UiScene;

use super::super::transfer::OutputTransferCache;
use super::super::{
    ExternalFrame, ExternalFramePlan, ExternalPrepare, ExternalRenderOutcome, ExternalSurface,
    ExternalSurfaceError, OutputPlan,
};
use crate::GpuWorkObservation;
use crate::scene_paint::{SubpixelOrder, SurfaceCursor, TargetPainted};
use crate::{
    AlphaEncoding, HostTextureRegistry, RenderTargetId, SceneGpuRendererRegistry,
    ScenePaintViewport, ScenePresentationParameters, ScenePresentationProfile, SceneWgpuPainter,
};

/// Where [`PresentationFrameDriver::encode`] finds the painter of a profile.
pub(crate) trait PresentationPainters {
    fn try_painter(
        &mut self,
        gpu: &GpuContext,
        profile: ScenePresentationProfile,
    ) -> Result<&mut SceneWgpuPainter, crate::ScenePaintError>;
}

/// A painter per profile.
impl PresentationPainters for HashMap<ScenePresentationProfile, SceneWgpuPainter> {
    fn try_painter(
        &mut self,
        gpu: &GpuContext,
        profile: ScenePresentationProfile,
    ) -> Result<&mut SceneWgpuPainter, crate::ScenePaintError> {
        match self.entry(profile) {
            std::collections::hash_map::Entry::Occupied(entry) => Ok(entry.into_mut()),
            std::collections::hash_map::Entry::Vacant(entry) => {
                Ok(entry.insert(SceneWgpuPainter::try_new_with_presentation(gpu, profile)?))
            }
        }
    }
}

/// One painter for every profile: the glyph and icon atlases, text caches
/// and URL images are shared, and each working format keeps its pipelines.
impl PresentationPainters for Option<SceneWgpuPainter> {
    fn try_painter(
        &mut self,
        gpu: &GpuContext,
        profile: ScenePresentationProfile,
    ) -> Result<&mut SceneWgpuPainter, crate::ScenePaintError> {
        let painter = match self {
            Some(painter) => painter,
            None => self.insert(SceneWgpuPainter::try_new_with_presentation(gpu, profile)?),
        };
        painter.try_select_presentation(profile)?;
        Ok(painter)
    }
}

#[derive(Clone)]
pub(crate) struct DirectPresentation {
    pub id: RenderTargetId,
    pub profile: ScenePresentationProfile,
    pub viewport: ScenePaintViewport,
    pub alpha: AlphaEncoding,
    pub text_aa: Option<SubpixelOrder>,
    pub parameters: ScenePresentationParameters,
    /// What the target still shows, when it kept its pixels from an earlier
    /// direct frame: the cursor that frame's [`RecordedPresentation::painted`]
    /// carried. The painter then writes only what has changed since.
    pub held: Option<SurfaceCursor>,
}

/// Explicit inputs contributing to a retained presentation's host revision.
/// All hosts (`PresentationDriver`, `WindowOutputState`, `ExternalSurface::render`)
/// hash through [`compute_host_revision`] so no independent host state is omitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HostRevisionInputs {
    pub base_revision: u64,
    pub surface_generation: u64,
    pub renderer_revision: Option<Option<u64>>,
    pub producer_revision: Option<Option<u64>>,
    pub resource_revision: u64,
    pub image_revision: u64,
    pub volatile_tick: Option<u64>,
}

impl HostRevisionInputs {
    #[cfg(any(feature = "hosted", test))]
    pub(crate) const fn zero() -> Self {
        Self {
            base_revision: 0,
            surface_generation: 0,
            renderer_revision: None,
            producer_revision: None,
            resource_revision: 0,
            image_revision: 0,
            volatile_tick: None,
        }
    }

    #[cfg(any(feature = "hosted", test))]
    pub(crate) const fn is_volatile(self) -> bool {
        matches!(self.renderer_revision, Some(None))
            || matches!(self.producer_revision, Some(None))
            || self.volatile_tick.is_some()
    }
}

pub(crate) fn compute_host_revision(inputs: HostRevisionInputs) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    inputs.base_revision.hash(&mut hasher);
    inputs.surface_generation.hash(&mut hasher);
    inputs.renderer_revision.hash(&mut hasher);
    inputs.producer_revision.hash(&mut hasher);
    inputs.resource_revision.hash(&mut hasher);
    inputs.image_revision.hash(&mut hasher);
    inputs.volatile_tick.hash(&mut hasher);
    hasher.finish()
}

#[derive(Clone, Copy)]
pub(crate) struct RetainedPresentation {
    pub revision: u64,
    pub image_revision: u64,
    pub viewport: ScenePaintViewport,
    pub alpha: AlphaEncoding,
    pub parameters: ScenePresentationParameters,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PresentationRoute {
    Idle,
    Direct,
    Retained,
    Shared,
    Separate,
}

pub(crate) struct PreparedPresentation {
    pub route: PresentationRoute,
    direct: Option<DirectPresentation>,
    retained: Option<(ExternalFramePlan, RetainedPresentation)>,
    pub outcome: Option<ExternalRenderOutcome>,
}

impl PreparedPresentation {
    pub fn new(
        direct: Option<DirectPresentation>,
        retained: Option<(ExternalFramePlan, RetainedPresentation)>,
        plan: Option<&OutputPlan>,
    ) -> Self {
        let route = match (direct.is_some(), retained.is_some()) {
            (false, false) => PresentationRoute::Idle,
            (true, false) => PresentationRoute::Direct,
            (false, true) => PresentationRoute::Retained,
            (true, true)
                if plan.is_some_and(|plan| plan.groups.len() == 1 && plan.render_count() == 1) =>
            {
                PresentationRoute::Shared
            }
            (true, true) => PresentationRoute::Separate,
        };
        Self {
            route,
            direct,
            retained,
            outcome: None,
        }
    }
}

pub(crate) struct RecordedRetained {
    pub plan: ExternalFramePlan,
    pub texture: GpuTexture,
}

pub(crate) struct RecordedPresentation {
    pub retained: Option<RecordedRetained>,
    pub retained_error: Option<ExternalSurfaceError>,
    pub direct_ui: bool,
    /// What the direct paint left on its target; empty when there was none.
    pub painted: TargetPainted,
    pub shared: bool,
    pub gpu_work: Option<GpuWorkObservation>,
}

pub(crate) fn accumulate_gpu_work(
    total: &mut Option<GpuWorkObservation>,
    work: Option<GpuWorkObservation>,
) {
    if let Some(work) = work {
        let total = total.get_or_insert_with(GpuWorkObservation::default);
        total.batch_rebuilds = total.batch_rebuilds.saturating_add(work.batch_rebuilds);
        total.draw_batches = total.draw_batches.saturating_add(work.draw_batches);
        total.draw_calls = total.draw_calls.saturating_add(work.draw_calls);
        total.gpu_upload_bytes = total.gpu_upload_bytes.saturating_add(work.gpu_upload_bytes);
        total.gpu_buffer_reallocations = total
            .gpu_buffer_reallocations
            .saturating_add(work.gpu_buffer_reallocations);
    }
}

pub(crate) struct CompletedPresentation {
    pub outcome: ExternalRenderOutcome,
    pub lease: Option<ExternalFrame>,
}

pub(crate) struct PresentationFrameDriver;

impl PresentationFrameDriver {
    /// Advance asynchronous resources before any retained dirty decision.
    pub fn refresh_image_revision(painter: &mut SceneWgpuPainter) -> u64 {
        painter.refresh_image_resources();
        painter.image_revision()
    }

    /// No direct-only allocation or planner dispatch: the prepared direct
    /// target is a stack value. Retained dirty selection lives here for all
    /// hosts, and sharing is selected from their cached consumer topology.
    pub fn prepare(
        scene: &UiScene,
        direct: Option<DirectPresentation>,
        retained: Option<(&mut ExternalSurface, RetainedPresentation)>,
        plan: Option<&OutputPlan>,
        textures: Option<&HostTextureRegistry>,
    ) -> Result<PreparedPresentation, ExternalSurfaceError> {
        let mut retained_plan = None;
        let mut outcome = None;
        if let Some((surface, request)) = retained {
            match surface.prepare_with_image_revision(
                scene,
                request.revision,
                request.image_revision,
                request.viewport,
                textures,
            )? {
                ExternalPrepare::Record(record) => {
                    retained_plan = Some((record, request));
                }
                ExternalPrepare::Reused {
                    resource_generation,
                    content_revision,
                } => {
                    outcome = Some(ExternalRenderOutcome::Reused {
                        resource_generation,
                        content_revision,
                    });
                }
                ExternalPrepare::Deferred => outcome = Some(ExternalRenderOutcome::Deferred),
            }
        }
        let mut prepared = PreparedPresentation::new(direct, retained_plan, plan);
        prepared.outcome = outcome;
        Ok(prepared)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        prepared: PreparedPresentation,
        scene: &UiScene,
        retained_scene: Option<&UiScene>,
        frame: &mut FrameContext,
        gpu: &GpuContext,
        painters: &mut impl PresentationPainters,
        mut surface: Option<&mut ExternalSurface>,
        direct_target: Option<&GpuRenderTarget>,
        transfer: Option<&mut OutputTransferCache>,
        textures: Option<&HostTextureRegistry>,
        renderers: Option<&SceneGpuRendererRegistry>,
        fetch_host: Option<SharedFetchHost>,
    ) -> Result<RecordedPresentation, ExternalSurfaceError> {
        let mut recorded = RecordedPresentation {
            retained: None,
            retained_error: None,
            direct_ui: false,
            painted: TargetPainted::default(),
            shared: prepared.route == PresentationRoute::Shared,
            gpu_work: None,
        };
        if matches!(
            prepared.route,
            PresentationRoute::Direct | PresentationRoute::Separate
        ) {
            let (painted, work) = Self::encode_direct(
                prepared.direct.as_ref().expect("direct route has a target"),
                scene,
                frame,
                gpu,
                painters,
                direct_target.expect("presenter supplied its direct target"),
                textures,
                renderers,
                fetch_host.clone(),
            )?;
            recorded.direct_ui = true;
            recorded.painted = painted;
            accumulate_gpu_work(&mut recorded.gpu_work, work);
        }
        if let Some((plan, request)) = prepared.retained {
            let surface = surface.as_mut().expect("retained route has a producer");
            let profile = surface.config().presentation;
            let painter = painters.try_painter(gpu, profile)?;
            painter.set_resource_fetch_host(fetch_host.clone());
            let result = Self::encode_retained(
                surface,
                plan,
                request,
                painter,
                retained_scene.unwrap_or(scene),
                frame,
                if retained_scene.is_some() {
                    None
                } else {
                    textures
                },
                if retained_scene.is_some() {
                    None
                } else {
                    renderers
                },
            );
            match result {
                Ok(retained) => {
                    recorded.retained = Some(retained);
                    accumulate_gpu_work(&mut recorded.gpu_work, painter.last_gpu_work());
                }
                Err(error) if prepared.direct.is_some() => {
                    recorded.retained_error = Some(error);
                    recorded.shared = false;
                    if !recorded.direct_ui {
                        let (painted, work) = Self::encode_direct(
                            prepared
                                .direct
                                .as_ref()
                                .expect("presenter has a direct fallback"),
                            scene,
                            frame,
                            gpu,
                            painters,
                            direct_target.expect("presenter supplied its direct target"),
                            textures,
                            renderers,
                            fetch_host,
                        )?;
                        recorded.direct_ui = true;
                        recorded.painted = painted;
                        accumulate_gpu_work(&mut recorded.gpu_work, work);
                    }
                }
                Err(error) => return Err(error),
            }
        }
        if recorded.shared {
            let source = &recorded
                .retained
                .as_ref()
                .expect("shared route recorded canonical content")
                .texture;
            let target = direct_target.expect("shared presenter supplied its target");
            let op = super::super::transfer::TransferOp::Blit {
                source_srgb: source.format().is_srgb(),
            };
            transfer
                .expect("shared route requires a transfer cache")
                .record(gpu, frame, source, target, op)?;
            nana_diagnostics::metric!(nana_diagnostics::framework::gpu::OUTPUT_EXTRA_PASSES);
            nana_diagnostics::metric!(nana_diagnostics::framework::gpu::OUTPUT_GPU_CONVERT_PASSES);
            accumulate_gpu_work(
                &mut recorded.gpu_work,
                Some(GpuWorkObservation {
                    draw_batches: 1,
                    draw_calls: 1,
                    ..Default::default()
                }),
            );
        }
        Ok(recorded)
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_direct(
        direct: &DirectPresentation,
        scene: &UiScene,
        frame: &mut FrameContext,
        gpu: &GpuContext,
        painters: &mut impl PresentationPainters,
        target: &GpuRenderTarget,
        textures: Option<&HostTextureRegistry>,
        renderers: Option<&SceneGpuRendererRegistry>,
        fetch_host: Option<SharedFetchHost>,
    ) -> Result<(TargetPainted, Option<GpuWorkObservation>), ExternalSurfaceError> {
        let painter = painters.try_painter(gpu, direct.profile)?;
        painter.set_resource_fetch_host(fetch_host);
        let (_, painted) = painter.paint_onto(
            crate::PaintRequest::new(scene, frame, target, direct.viewport)
                .target_id(direct.id)
                .options(crate::scene_paint::ScenePaintOptions {
                    alpha: direct.alpha,
                    text_aa: direct.text_aa,
                    damage: None,
                    presentation: direct.parameters,
                })
                .maybe_host_textures(textures)
                .maybe_gpu_renderers(renderers),
            direct.held.as_ref(),
        )?;
        Ok((painted, painter.last_gpu_work()))
    }

    /// Only the frame that actually encoded a reservation can publish it.
    /// Both presenters and headless drivers settle through this same seam.
    pub fn finish(
        surface: &mut ExternalSurface,
        recorded: RecordedRetained,
        submission: &GpuSubmission,
        lease: bool,
    ) -> Result<CompletedPresentation, ExternalSurfaceError> {
        let outcome = surface.bind_submission(recorded.plan, submission)?;
        let lease = if lease {
            Some(surface.lease_submitted(submission)?)
        } else {
            None
        };
        Ok(CompletedPresentation { outcome, lease })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn encode_retained(
        surface: &mut ExternalSurface,
        plan: ExternalFramePlan,
        request: RetainedPresentation,
        painter: &mut SceneWgpuPainter,
        scene: &UiScene,
        frame: &mut FrameContext,
        textures: Option<&HostTextureRegistry>,
        renderers: Option<&SceneGpuRendererRegistry>,
    ) -> Result<RecordedRetained, ExternalSurfaceError> {
        if let Err(error) = surface.record_with_presentation(
            &plan,
            frame,
            Some(painter),
            scene,
            request.viewport,
            textures,
            renderers,
            request.alpha,
            request.parameters,
        ) {
            // A failed paint may have encoded partial target work. Keep its
            // reservation until this frame completes (or is discarded), but
            // never return a publishable plan to the presenter.
            frame.keep_alive_until_complete(plan);
            return Err(error);
        }
        Ok(RecordedRetained {
            texture: surface.plan_texture(&plan)?.clone(),
            plan,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_host_revision_varies_with_every_independent_input() {
        let base = HostRevisionInputs::zero();
        let baseline = compute_host_revision(base);
        let variants = [
            HostRevisionInputs {
                base_revision: 1,
                ..base
            },
            HostRevisionInputs {
                surface_generation: 1,
                ..base
            },
            HostRevisionInputs {
                renderer_revision: Some(None),
                ..base
            },
            HostRevisionInputs {
                renderer_revision: Some(Some(1)),
                ..base
            },
            HostRevisionInputs {
                producer_revision: Some(None),
                ..base
            },
            HostRevisionInputs {
                producer_revision: Some(Some(1)),
                ..base
            },
            HostRevisionInputs {
                resource_revision: 1,
                ..base
            },
            HostRevisionInputs {
                image_revision: 1,
                ..base
            },
            HostRevisionInputs {
                volatile_tick: Some(0),
                ..base
            },
            HostRevisionInputs {
                volatile_tick: Some(1),
                ..base
            },
        ];
        for variant in variants {
            assert_ne!(
                compute_host_revision(variant),
                baseline,
                "variant {variant:?} must invalidate host revision"
            );
        }
        assert!(
            HostRevisionInputs {
                renderer_revision: Some(None),
                ..base
            }
            .is_volatile()
        );
        assert!(
            HostRevisionInputs {
                producer_revision: Some(None),
                ..base
            }
            .is_volatile()
        );
        assert!(!base.is_volatile());
    }
}
