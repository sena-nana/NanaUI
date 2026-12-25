//! Overlay formatting-context slot placement. Uses the shared intrinsic and
//! placement authority; slots remain ordinary retained child identities.

use super::*;

struct LayoutOverlaySlotPlacer<'a, 'b> {
    viewport: LayoutViewport,
    parent_font_px: f32,
    nodes: &'a mut LayoutInputMap<'b>,
    intrinsic: &'a mut PassIntrinsicCache,
    output: &'a mut PassOutput,
    scope: Option<&'a ScopeContext<'a>>,
}

impl crate::widget_visual::OverlaySlotPlacer for LayoutOverlaySlotPlacer<'_, '_> {
    fn world(&self) -> &crate::UiWorld {
        self.nodes.world
    }

    fn has_slot(&mut self, id: StableNodeId) -> Result<bool, UiWorldError> {
        Ok(self.nodes.get(id)?.is_some())
    }

    fn omits_box(&mut self, id: StableNodeId) -> Result<bool, UiWorldError> {
        Ok(self
            .nodes
            .get(id)?
            .is_some_and(|node| node.style.omits_box()))
    }

    fn measure_slot(
        &mut self,
        id: StableNodeId,
        available: [f32; 2],
        direction: Option<FlexDirection>,
    ) -> Result<[f32; 2], UiWorldError> {
        let size = intrinsic_size_scoped(
            id,
            Size::new(available[0], available[1]),
            direction,
            self.viewport,
            self.parent_font_px,
            self.nodes,
            self.intrinsic,
            self.scope,
        )?;
        Ok([size.width, size.height])
    }

    fn place_slot(
        &mut self,
        id: StableNodeId,
        origin: [f32; 2],
        size: [f32; 2],
        containing: [f32; 2],
    ) -> Result<(), UiWorldError> {
        place_modal_slot(
            id,
            Point {
                x: origin[0],
                y: origin[1],
            },
            Size::new(size[0], size[1]),
            Size::new(containing[0], containing[1]),
            self.viewport,
            self.parent_font_px,
            self.nodes,
            self.intrinsic,
            self.output,
            self.scope,
        )
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn place_overlay_slots(
    id: StableNodeId,
    origin: Point,
    size: Size,
    viewport: LayoutViewport,
    parent_font_px: f32,
    nodes: &mut LayoutInputMap<'_>,
    intrinsic: &mut PassIntrinsicCache,
    output: &mut PassOutput,
    scope: Option<&ScopeContext<'_>>,
) -> Result<(), UiWorldError> {
    let Some(visual) = nodes.world.widget_visual_ref(id).cloned() else {
        return Ok(());
    };
    let mut placer = LayoutOverlaySlotPlacer {
        viewport,
        parent_font_px,
        nodes,
        intrinsic,
        output,
        scope,
    };
    let _ = visual.place_overlay_slots(
        id,
        [origin.x, origin.y],
        [size.width, size.height],
        &mut placer,
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn place_modal_slot(
    id: StableNodeId,
    origin: Point,
    size: Size,
    containing: Size,
    viewport: LayoutViewport,
    parent_font_px: f32,
    nodes: &mut LayoutInputMap<'_>,
    intrinsic: &mut PassIntrinsicCache,
    output: &mut PassOutput,
    scope: Option<&ScopeContext<'_>>,
) -> Result<(), UiWorldError> {
    let Some(child_style) = nodes.get(id)?.map(|node| node.style.to_arc()) else {
        return Ok(());
    };
    if subtree_unchanged(
        id,
        origin,
        size,
        containing,
        child_style.as_ref(),
        fonts_of(child_style.as_ref(), parent_font_px),
        nodes.world.containing_writing(id),
        scope,
    ) {
        return Ok(());
    }
    place_node_scoped(
        id,
        origin,
        size,
        containing,
        viewport,
        parent_font_px,
        None,
        nodes,
        intrinsic,
        output,
        scope,
    )
}
