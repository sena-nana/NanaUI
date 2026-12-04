//! Shared projection attributes. Geometry is retained across scroll updates.
use super::*;

pub(super) fn compose_world_local(
    world: AffineTransform,
    local: AffineTransform,
) -> AffineTransform {
    if local == AffineTransform::IDENTITY {
        world
    } else if world == AffineTransform::IDENTITY {
        local
    } else {
        world.then(local)
    }
}

/// A retained primitive with the current inherited transform and clip chain.
/// Dereferencing exposes its immutable geometry; no geometry is regenerated.
///
/// The geometry is in its node's own coordinates ([`ScenePrimitive::bounds`]):
/// it is drawn put at [`Self::origin`] -- one add per coordinate, before
/// anything else -- and then through [`Self::transform`]. The origin is
/// where the node stands, not a translation to snap: a painter that puts
/// a scroll's translation on whole pixels puts the origin nowhere but where
/// it is, as it would a box laid out there.
pub struct SceneDraw<'a> {
    pub primitive: &'a ScenePrimitive,
    /// Where the primitive's geometry is put before [`Self::transform`]:
    /// its node's origin on the page, or the page's own for a record on the
    /// page.
    pub origin: [f32; 2],
    /// From the page, where the geometry is once at [`Self::origin`], to
    /// where it is drawn.
    pub transform: AffineTransform,
    /// The clips that cut it, on the page under their own transforms.
    pub clips: Arc<[ClipRegion]>,
    /// Logical primitive opacity with compositor layer factors applied.
    pub paint_opacity: f32,
    /// The rebuild that last wrote this primitive. Unchanged between two
    /// frames means the scene handed back the one it already had, so
    /// everything the primitive is made of — its text, its box, its style —
    /// is the same. A painter that keeps its own resolved copy can answer
    /// from it instead of deriving the question again.
    pub revision: u64,
}
impl std::ops::Deref for SceneDraw<'_> {
    type Target = ScenePrimitive;
    fn deref(&self) -> &Self::Target {
        self.primitive
    }
}

impl SceneDraw<'_> {
    /// `rect`, any of the primitive's own geometry, put at [`Self::origin`]:
    /// on the page, before [`Self::transform`].
    pub fn place(&self, rect: SceneRect) -> SceneRect {
        super::offset_rect(rect, self.origin)
    }

    /// The primitive's bounds on the page, before [`Self::transform`].
    pub fn placed_bounds(&self) -> SceneRect {
        self.place(self.primitive.bounds)
    }

    /// [`Self::transform`] after the move to [`Self::origin`]: from the
    /// primitive's own geometry to where it is drawn, for a reader that
    /// does not put either on a pixel grid.
    pub fn geometry_transform(&self) -> AffineTransform {
        let [x, y] = self.origin;
        self.transform
            .then(AffineTransform::from_matrix([1.0, 0.0, 0.0, 1.0, x, y]))
    }
}

impl UiScene {
    /// Current projected node bounds, including ancestor scrolling. Unknown
    /// projective bounds return `None`, requiring conservative composition.
    pub fn draw_node_bounds(&self, id: StableNodeId) -> Option<SceneRect> {
        let transform = self.derived_projection().node_world_transform(id)?;
        super::visibility::transform(self.node_bounds(id)?, transform)
    }

    /// [`Self::draw_node_bounds`] of `rect`, given in `id`'s layout space
    /// ([`Self::node_bounds`]): any rectangle of its record or primitives.
    pub fn draw_node_rect(&self, id: StableNodeId, rect: SceneRect) -> Option<SceneRect> {
        let transform = self.derived_projection().node_world_transform(id)?;
        super::visibility::transform(rect, transform)
    }

    pub fn draw_primitive(&self, id: PrimitiveId) -> Option<SceneDraw<'_>> {
        let (primitive, revision, inherited_clips) = self.primitive_placed_at(id)?;
        let paint_opacity = self.compositor_primitive_opacity(primitive);
        let tables = self.derived_projection();
        let (origin, world, parent_clips) = if super::is_triggered_overlay_surface(primitive.id) {
            if !self.nodes.contains_key(&primitive.node) {
                return None;
            }
            (
                self.paint_origin_of(primitive.node),
                tables
                    .hanging_transform(primitive.node)
                    .unwrap_or(AffineTransform::IDENTITY),
                tables.empty_clips(),
            )
        } else {
            let idx = tables.node_idx(primitive.node)?;
            (
                tables.paint_origins[idx],
                tables.node_world_transforms[idx],
                &tables.draw_parent_states[idx].2,
            )
        };
        let transform = compose_world_local(world, primitive.transform);
        let clips = self.placed_own_clips(
            primitive,
            revision,
            parent_clips,
            inherited_clips,
            world,
            origin,
            &tables,
        );
        Some(SceneDraw {
            primitive,
            origin,
            transform,
            clips,
            paint_opacity,
            revision,
        })
    }

    /// `primitive`'s clip chain as drawn: `parent_clips` (already on the page),
    /// followed by its own clips from `own_from` on composed forward through
    /// `world` and put at `origin`.
    #[allow(clippy::too_many_arguments)]
    fn placed_own_clips(
        &self,
        primitive: &ScenePrimitive,
        revision: u64,
        parent_clips: &Arc<[ClipRegion]>,
        own_from: usize,
        world: AffineTransform,
        origin: [f32; 2],
        tables: &super::derived::SceneProjectionTables,
    ) -> Arc<[ClipRegion]> {
        let own_from = own_from.min(primitive.clips.len());
        let own = &primitive.clips[own_from..];
        if own.is_empty() {
            return Arc::clone(parent_clips);
        }
        if let Some((stored_build, clips)) = tables.placed_clips.get(&primitive.id)
            && *stored_build == revision
        {
            return Arc::clone(clips);
        }
        if origin == [0.0, 0.0]
            && world == AffineTransform::IDENTITY
            && own_from == parent_clips.len()
            && primitive.clips[..own_from] == parent_clips[..]
        {
            return Arc::clone(&primitive.clips);
        }
        let mut clips = parent_clips.to_vec();
        clips.extend(own.iter().cloned().map(|mut clip| {
            clip.transform = compose_world_local(world, clip.transform);
            clip.bounds = super::offset_rect(clip.bounds, origin);
            clip
        }));
        clips.into()
    }

    /// [`Self::draw_primitive`]'s world transform before `primitive.transform`,
    /// for stationary clips that sit in the node's own frame.
    pub(super) fn world_transform(&self, primitive: &ScenePrimitive) -> Option<AffineTransform> {
        let tables = self.derived_projection();
        if super::is_triggered_overlay_surface(primitive.id) {
            if !self.nodes.contains_key(&primitive.node) {
                return None;
            }
            Some(
                tables
                    .hanging_transform(primitive.node)
                    .unwrap_or(AffineTransform::IDENTITY),
            )
        } else {
            tables.node_world_transform(primitive.node)
        }
    }

    /// [`Self::draw_primitive`]'s transform alone, for a primitive already in
    /// hand.
    pub(super) fn draw_transform(&self, primitive: &ScenePrimitive) -> Option<AffineTransform> {
        Some(compose_world_local(
            self.world_transform(primitive)?,
            primitive.transform,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_runtime::scene_contract::{ComponentElevation, ComponentTextRegion};
    use nana_ui_runtime::{ComputedStyle, NodeKind, NodeStyle};

    fn id(value: u64) -> StableNodeId {
        StableNodeId::new(value).unwrap()
    }

    fn node(value: u64, parent: Option<u64>, children: &[u64]) -> ExtractedNode {
        ExtractedNode {
            extracted_layout: None,
            custom_paint: None,
            chrome_radii: nana_ui_core::ChromeRadii::default(),
            id: id(value),
            kind: Arc::new(NodeKind::Element { tag: "div".into() }),
            parent: parent.map(id),
            visual_parent: None,
            overlay_visual_parent: None,
            children: Arc::new(children.iter().copied().map(id).collect()),
            layout: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 80.0,
            },
            local_layout: Default::default(),
            layout_frame: nana_ui_runtime::LayoutFrame::Page,
            scroll_offset: Default::default(),
            source_style: NodeStyle::default(),
            style: Arc::new(ComputedStyle {
                background: Some([0.0, 1.0, 0.0, 1.0]),
                ..Default::default()
            }),
            text: None,
            text_metrics: None,
            text_layout: None,
            text_preserve_lines: false,
            z_index: 0,
            focused: false,
            editable: false,
            text_spans: Vec::new(),
            widget_paint: None,
            custom_render: None,
            drop_hover: None,
            document_text_selection: Vec::new(),
            document_text_selection_color: [0.0; 4],
            compositor: Default::default(),
            rich_text: None,
            rich_editor: None,
            glyph_presentation: None,
        }
    }

    fn title(bounds: LayoutBox) -> ComponentTextRegion {
        ComponentTextRegion {
            bounds,
            content: "".into(),
            color: None,
            font_size: 14.0,
            font_weight: None,
        }
    }

    fn set_component_clip(
        parent: &mut ExtractedNode,
        modal: bool,
        height: f32,
        body_root: Option<StableNodeId>,
    ) {
        let surface = LayoutBox {
            height,
            ..parent.layout
        };
        let body = LayoutBox {
            height: height / 2.0,
            ..parent.layout
        };
        if modal {
            let modal_visual = nana_ui_runtime::ModalFrameVisual {
                title: "".into(),
                description: None,
                body_text: None,
                kind: nana_ui_runtime::ModalSurfaceKind::Dialog(Default::default()),
                busy: false,
                danger: false,
                slots: nana_ui_runtime::ModalSlots {
                    body: body_root,
                    ..Default::default()
                },
                surface_painter: None,
            };
            let modal_geom = nana_ui_runtime::ModalFrameGeometry {
                scrim: parent.layout,
                surface,
                body,
                title: title(parent.layout),
                description: None,
                body_text: None,
                background: [0.0; 4],
                border: [0.0; 4],
                elevation: ComponentElevation::surface_shadow(nana_ui_core::ThemeAppearance::Light),
                corner_radius: 10.0,
                header_divider: None,
                footer_divider: None,
                scrim_color: [0.0, 0.0, 0.0, 0.45],
                scrim_blur: 0.0,
                scrim_opacity: 1.0,
                surface_paint: None,
            };
            parent.widget_paint = Some(Arc::new(
                modal_visual.paint_with_geometry(&modal_geom, parent.layout),
            ));
        } else {
            parent.layout = surface;
            let mut paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
                owns_node_text: true,
                suppress_root_surface: true,
                clips_descendants: true,
                ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
            };
            let title_region = title(parent.layout);
            paint.push(
                2,
                nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
                    nana_ui_runtime::scene_contract::WidgetText {
                        bounds: title_region.bounds,
                        content: title_region.content,
                        color: title_region.color,
                        paint_color: None,
                        font_size: title_region.font_size,
                        font_weight: title_region.font_weight,
                        horizontal_alignment: nana_ui_runtime::TextHorizontalAlignment::Start,
                        vertical_alignment: nana_ui_runtime::TextVerticalAlignment::Top,
                        ellipsis: false,
                        wrap: true,
                        max_lines: None,
                        italic: None,
                        underline: None,
                        line_through: None,
                        suppress_spans: false,
                        preserve_lines: None,
                        unstyled_glyph: false,
                        line_height: Some(None),
                        retained_text: nana_ui_runtime::scene_contract::WidgetRetainedText::None,
                        tabular_nums: false,
                        ..Default::default()
                    },
                ),
            );
            parent.widget_paint = Some(Arc::new(paint));
        }
    }

    #[test]
    fn component_clip_geometry_and_modal_body_membership_update_retained_children() {
        for modal in [false, true] {
            let mut parent = node(1, None, &[2, 3]);
            let child = node(2, Some(1), &[]);
            let other = node(3, Some(1), &[]);
            set_component_clip(&mut parent, modal, 80.0, Some(id(2)));
            let mut scene = UiScene::new();
            scene.apply_delta([parent.clone(), child.clone(), other.clone()], []);
            let primitive = scene.primitives().find(|p| p.node == id(2)).unwrap().id;
            let retained = scene.primitive(primitive).unwrap().clone();
            let plan = scene.frame_plan().unwrap();
            for (height, body_root) in [
                (40.0, Some(id(2))),
                (40.0, Some(id(3))),
                (60.0, Some(id(3))),
            ] {
                set_component_clip(&mut parent, modal, height, body_root);
                let delta = scene.apply_delta([parent.clone()], []);
                let mut fresh = UiScene::new();
                fresh.apply_delta([parent.clone(), child.clone(), other.clone()], []);
                assert_eq!(
                    scene.draw_primitive(primitive).unwrap().clips,
                    fresh.draw_primitive(primitive).unwrap().clips
                );
                assert_eq!(
                    scene.primitive(primitive).unwrap(),
                    &retained,
                    "invertible child geometry remains retained"
                );
                assert!(Arc::ptr_eq(&plan, &scene.frame_plan().unwrap()));
                assert_eq!(
                    delta.stats.rebuilt_primitives,
                    scene.primitives_for_node(id(1)).count()
                );
            }
        }
    }

    #[test]
    fn projective_and_singular_descendants_stay_retained_when_ancestor_moves_or_scrolls() {
        for projective in [false, true] {
            let mut parent = node(1, None, &[2, 3]);
            Arc::make_mut(&mut parent.source_style.layout)
                .transforms
                .transform = Some(Default::default());
            let mut child = node(2, Some(1), &[]);
            if projective {
                Arc::make_mut(&mut child.source_style.layout)
                    .transforms
                    .transform_3d = Some(
                    nana_ui_core::PaintMat4::perspective(800.0)
                        .unwrap()
                        .then(nana_ui_core::PaintMat4::rotate_y(30_f32.to_radians())),
                );
            } else {
                Arc::make_mut(&mut child.source_style.layout)
                    .transforms
                    .transform = Some(nana_ui_core::PaintTransform {
                    a: 0.0,
                    ..Default::default()
                });
            }
            let sibling = node(3, Some(1), &[]);
            let mut scene = UiScene::new();
            scene.apply_delta([parent.clone(), child.clone(), sibling.clone()], []);
            let primitive = scene.primitives().find(|p| p.node == id(2)).unwrap().id;
            let sibling_primitive = scene.primitives().find(|p| p.node == id(3)).unwrap().id;
            let retained = scene.primitive(sibling_primitive).unwrap().clone();
            let retained_child = scene.primitive(primitive).unwrap().clone();
            let plan = scene.frame_plan().unwrap();
            scene
                .visible_operations(SceneRect {
                    x: 0.0,
                    y: 0.0,
                    width: 100.0,
                    height: 80.0,
                })
                .unwrap();
            for x in [200.0, 400.0] {
                Arc::make_mut(&mut parent.source_style.layout)
                    .transforms
                    .transform
                    .as_mut()
                    .unwrap()
                    .e = x;
                let delta = scene.apply_delta([parent.clone()], []);
                let mut fresh = UiScene::new();
                fresh.apply_delta([parent.clone(), child.clone(), sibling.clone()], []);
                assert_eq!(
                    scene.draw_primitive(primitive).unwrap().transform,
                    fresh.draw_primitive(primitive).unwrap().transform
                );
                assert_eq!(scene.primitive(primitive).unwrap(), &retained_child);
                assert_eq!(scene.primitive(sibling_primitive).unwrap(), &retained);
                assert_eq!(
                    delta.stats.rebuilt_primitives,
                    scene.primitives_for_node(id(1)).count()
                );
                assert!(Arc::ptr_eq(&plan, &scene.frame_plan().unwrap()));
                let viewport = SceneRect {
                    x,
                    y: 0.0,
                    width: 100.0,
                    height: 80.0,
                };
                assert_eq!(
                    scene.visible_operations(viewport).unwrap(),
                    fresh.visible_operations(viewport).unwrap()
                );
            }
            // A plain scroll also keeps both the singular/projective child and
            // its sibling retained while updating draw transforms forward.
            parent.scroll_offset.y = 20.0;
            let delta = scene.apply_delta([parent.clone()], []);
            assert_eq!(scene.primitive(primitive).unwrap(), &retained_child);
            assert_eq!(scene.primitive(sibling_primitive).unwrap(), &retained);
            assert_eq!(
                delta.stats.rebuilt_primitives,
                scene.primitives_for_node(id(1)).count()
            );
            let mut fresh = UiScene::new();
            fresh.apply_delta([parent, child, sibling], []);
            assert_eq!(
                scene.draw_primitive(primitive).unwrap().transform,
                fresh.draw_primitive(primitive).unwrap().transform
            );
        }
    }

    #[test]
    fn removing_an_ancestor_drops_its_retained_descendants_clip_and_transform() {
        let mut parent = node(1, None, &[2]);
        Arc::make_mut(&mut parent.source_style.layout).overflow_y =
            nana_ui_core::OverflowSpec::Hidden;
        Arc::make_mut(&mut parent.source_style.layout)
            .transforms
            .transform = Some(nana_ui_core::PaintTransform {
            e: 30.0,
            ..Default::default()
        });
        let child = node(2, Some(1), &[]);
        let mut scene = UiScene::new();
        scene.apply_delta([parent, child.clone()], []);
        let primitive = scene.primitives().find(|p| p.node == id(2)).unwrap().id;
        assert!(!scene.draw_primitive(primitive).unwrap().clips.is_empty());
        scene.apply_delta([], [id(1)]);
        let mut fresh = UiScene::new();
        fresh.apply_delta([child], []);
        assert_eq!(
            scene.draw_primitive(primitive).unwrap().clips,
            fresh.draw_primitive(primitive).unwrap().clips
        );
        assert_eq!(
            scene.draw_primitive(primitive).unwrap().transform,
            fresh.draw_primitive(primitive).unwrap().transform
        );
    }

    /// `perspective` / `preserve-3d` fail a descendant's `matrix3d` closed
    /// rather than approximate a real 3D context, and that refusal has to be
    /// the same answer wherever it is asked. A node the rule takes a transform
    /// away from must not go on handing that transform to its own children, or
    /// it paints flat around a rotated inside.
    #[test]
    fn a_refused_3d_transform_is_not_handed_to_its_children() {
        let built = |closed: bool| {
            let mut root = node(1, None, &[2]);
            if closed {
                Arc::make_mut(&mut root.source_style.layout)
                    .transforms
                    .preserve_3d = true;
            }
            let mut middle = node(2, Some(1), &[3]);
            Arc::make_mut(&mut middle.source_style.layout)
                .transforms
                .transform_3d = Some(
                nana_ui_core::PaintMat4::perspective(800.0)
                    .unwrap()
                    .then(nana_ui_core::PaintMat4::rotate_y(30_f32.to_radians())),
            );
            let leaf = node(3, Some(2), &[]);
            let mut scene = UiScene::new();
            scene.apply_delta([root, middle, leaf], []);
            scene
        };
        let projected = |scene: &UiScene, node: StableNodeId| {
            let id = scene
                .primitives()
                .find(|primitive| primitive.node == node)
                .expect("a painted node")
                .id;
            scene.draw_primitive(id).expect("draw").transform
        };

        // Open context: the middle node rotates and its child rotates with it.
        let scene = built(false);
        let middle = projected(&scene, id(2));
        assert_ne!(
            middle,
            AffineTransform::IDENTITY,
            "an open context was meant to allow the 3D transform"
        );
        assert_eq!(
            projected(&scene, id(3)),
            middle,
            "an open context did not hand the 3D transform down"
        );

        // Closed: refused for the middle node, and refused below it too.
        let mut scene = built(true);
        let middle = projected(&scene, id(2));
        assert_eq!(
            middle,
            AffineTransform::IDENTITY,
            "the closed context did not refuse the 3D transform"
        );
        assert_eq!(
            projected(&scene, id(3)),
            middle,
            "a refused 3D transform was still handed to the child"
        );

        // The same answer on the way back through a bumped attribute epoch,
        // which re-derives the leaf's projection from the *presented* walk
        // instead of reading the one baked into its primitive. The two have to
        // refuse the same transform or the delta between them moves the leaf.
        let mut recoloured = node(1, None, &[2]);
        Arc::make_mut(&mut recoloured.source_style.layout)
            .transforms
            .preserve_3d = true;
        Arc::make_mut(&mut recoloured.source_style.layout)
            .paint_colors
            .background = Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0]));
        scene.apply_delta([recoloured], []);
        assert_eq!(
            projected(&scene, id(3)),
            middle,
            "re-deriving the leaf's projection reopened the closed context"
        );
    }
}
