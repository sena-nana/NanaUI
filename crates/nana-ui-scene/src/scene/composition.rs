//! Scene composition projection.

use super::*;

/// Structural frame program. Resource contents and bindings are deliberately
/// resolved at consumption time, so a texture update does not compile a graph.
#[derive(Debug)]
pub struct FramePlan {
    pub operations: Arc<[RenderOperation]>,
    pub preparations: Arc<[PrimitiveId]>,
    pub custom_nodes: Arc<[PrimitiveId]>,
    pub image_urls: Arc<[Arc<str>]>,
    pub host_texture_slots: Arc<[nana_ui_runtime::TextureSlotName]>,
}

impl FramePlan {
    /// Deduplicated, sorted image URLs referenced by surfaces, masks, or borders.
    pub fn image_urls(&self) -> &[Arc<str>] {
        &self.image_urls
    }

    /// Deduplicated, sorted `nana.host-texture` slot names referenced by custom nodes.
    pub fn host_texture_slots(&self) -> &[nana_ui_runtime::TextureSlotName] {
        &self.host_texture_slots
    }

    pub(super) fn summaries_match(&self, scene: &UiScene) -> bool {
        let (urls, slots) = collect_plan_resources(scene.primitives());
        self.image_urls == urls && self.host_texture_slots == slots
    }
}

impl UiScene {
    pub fn frame_plan(&self) -> Result<Arc<FramePlan>, FramePlanError> {
        if let Some(plan) = self.derived_frame_plan() {
            self.validate_plan_resources(&plan)?;
            return Ok(plan);
        }
        let plan = self.compile_frame_plan()?;
        self.set_derived_frame_plan(Arc::clone(&plan));
        Ok(plan)
    }

    /// [`Self::frame_plan`] ignoring the cache: one pass over the primitives
    /// in paint order. The retained-projection audit needs the answer the
    /// cache is claiming to stand in for, and a benchmark its cost.
    ///
    /// Operations are the primitives in exact scene order, so a custom
    /// renderer encodes a real pass between ordinary UI items. Each
    /// external resource is prepared once, by its first primitive; the
    /// preparations are grouped by renderer and ordered by resource name.
    pub fn compile_frame_plan(&self) -> Result<Arc<FramePlan>, FramePlanError> {
        // One source of truth for the invariant: the public query and the
        // plan must never disagree about which frames are rejected.
        if let Some(resource) = self.conflicting_external_resource() {
            return Err(FramePlanError::ConflictingExternalResource(
                resource.to_string(),
            ));
        }
        // No conflict, so a resource has one renderer: keying by both
        // orders the preparations without a second map.
        let mut prepared: BTreeMap<(&Arc<str>, &Arc<str>), PrimitiveId> = BTreeMap::new();
        let mut custom_nodes = Vec::new();
        let mut operations = Vec::new();
        for primitive in self.primitives() {
            match &primitive.kind {
                ScenePrimitiveKind::Custom { node: custom, .. } if custom.payload.is_none() => {
                    prepared
                        .entry((&custom.renderer, &custom.resource))
                        .or_insert(primitive.id);
                    custom_nodes.push(primitive.id);
                    operations.push(RenderOperation::InvokeCustom(primitive.id));
                }
                _ => operations.push(RenderOperation::Draw(primitive.id)),
            }
        }
        let preparations = prepared.into_values().collect::<Vec<_>>();
        let (image_urls, host_texture_slots) = collect_plan_resources(self.primitives());
        Ok(Arc::new(FramePlan {
            operations: operations.into(),
            preparations: preparations.into(),
            custom_nodes: custom_nodes.into(),
            image_urls,
            host_texture_slots,
        }))
    }

    /// The first host-texture slot two nodes claim with different revisions
    /// (or different renderers), if any.
    ///
    /// Such a frame is rejected before anything is drawn — `frame_plan` fails
    /// and the painter draws nothing, so a single mismatched view blanks the
    /// whole frame rather than just itself. Hosts that bind one slot from
    /// several views (the same cover as an avatar and as a plain texture view,
    /// say) can assert this stays `None` without building a plan.
    pub fn conflicting_external_resource(&self) -> Option<Arc<str>> {
        let mut seen: BTreeMap<&Arc<str>, (&Arc<str>, u64)> = BTreeMap::new();
        for primitive in self.primitives() {
            let ScenePrimitiveKind::Custom { node: custom, .. } = &primitive.kind else {
                continue;
            };
            if custom.payload.is_some() {
                continue;
            }
            let claim = (&custom.renderer, custom.revision);
            match seen.get(&custom.resource) {
                Some(previous) if *previous != claim => {
                    return Some(Arc::clone(&custom.resource));
                }
                Some(_) => {}
                None => {
                    seen.insert(&custom.resource, claim);
                }
            }
        }
        None
    }

    fn validate_plan_resources(&self, plan: &FramePlan) -> Result<(), FramePlanError> {
        let mut revisions = HashMap::new();
        for id in plan.custom_nodes.iter() {
            let Some(ScenePrimitive {
                kind: ScenePrimitiveKind::Custom { node, .. },
                ..
            }) = self.primitive(*id)
            else {
                continue;
            };
            if node.payload.is_some() {
                continue;
            }
            if let Some(previous) =
                revisions.insert(&node.resource, (&node.renderer, node.revision))
                && previous != (&node.renderer, node.revision)
            {
                return Err(FramePlanError::ConflictingExternalResource(
                    node.resource.to_string(),
                ));
            }
        }
        Ok(())
    }
}

pub(super) fn collect_plan_resources<'a>(
    primitives: impl Iterator<Item = &'a ScenePrimitive>,
) -> (Arc<[Arc<str>]>, Arc<[nana_ui_runtime::TextureSlotName]>) {
    let mut urls: BTreeSet<Arc<str>> = BTreeSet::new();
    let mut slots: BTreeSet<nana_ui_runtime::TextureSlotName> = BTreeSet::new();
    for primitive in primitives {
        match &primitive.kind {
            ScenePrimitiveKind::Quad { surface, .. }
            | ScenePrimitiveKind::QuadBatch { surface, .. } => {
                collect_surface_urls(surface, &mut urls);
            }
            ScenePrimitiveKind::Custom { node, mask, .. } => {
                if let Some(nana_ui_core::MaskImage::Url(url)) = mask {
                    urls.insert(Arc::from(url.as_str()));
                }
                if node.payload.is_none() && node.is_host_texture() {
                    slots.insert(nana_ui_runtime::TextureSlotName::new(Arc::clone(
                        &node.resource,
                    )));
                }
            }
            _ => {}
        }
    }
    (
        urls.into_iter().collect::<Vec<_>>().into(),
        slots.into_iter().collect::<Vec<_>>().into(),
    )
}

fn collect_surface_urls(surface: &QuadSurfacePaint, urls: &mut BTreeSet<Arc<str>>) {
    if let Some(image) = surface.background_image.as_ref() {
        push_background_url(image, urls);
    }
    for image in &surface.background_layers {
        push_background_url(image, urls);
    }
    if let Some(image) = surface.content_image.as_ref() {
        push_background_url(image, urls);
    }
    if let Some(nana_ui_core::MaskImage::Url(url)) = surface.mask.as_ref() {
        urls.insert(Arc::from(url.as_str()));
    }
    if let Some(border) = surface.border_image.as_ref() {
        push_background_url(&border.source, urls);
    }
}

fn push_background_url(image: &BackgroundImage, urls: &mut BTreeSet<Arc<str>>) {
    if let BackgroundImage::Url { url, .. } = image {
        urls.insert(Arc::from(url.as_str()));
    }
}

pub(super) fn primitive_has_summary_resource(kind: &ScenePrimitiveKind) -> bool {
    match kind {
        ScenePrimitiveKind::Quad { surface, .. }
        | ScenePrimitiveKind::QuadBatch { surface, .. } => {
            let has_url = |img: &BackgroundImage| matches!(img, BackgroundImage::Url { .. });
            surface.background_image.as_ref().is_some_and(has_url)
                || surface.background_layers.iter().any(has_url)
                || surface.content_image.as_ref().is_some_and(has_url)
                || matches!(surface.mask.as_ref(), Some(nana_ui_core::MaskImage::Url(_)))
                || surface
                    .border_image
                    .as_ref()
                    .is_some_and(|b| has_url(&b.source))
        }
        ScenePrimitiveKind::Custom { node, mask, .. } => {
            matches!(mask, Some(nana_ui_core::MaskImage::Url(_)))
                || (node.payload.is_none() && node.is_host_texture())
        }
        _ => false,
    }
}
