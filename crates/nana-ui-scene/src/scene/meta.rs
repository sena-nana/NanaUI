//! Lightweight per-node scene metadata retained across frames instead of full
//! [`ExtractedNode`] copies.

use std::fmt::Write as _;
use std::sync::Arc;

use nana_ui_core::shared::Shared;
use nana_ui_core::{
    ClipPath, ColorFilter, DisplaySpec, LayoutStyle, LengthSpec, LineHeightSpec, MixBlendMode,
    OverflowSpec, ParentPerspective, PositionSpec, ScrollEdgeFade, TransformOrigin, TransformStyle,
    WritingContext,
};
use nana_ui_scene_ir::{
    ComponentElevation, ExtractedCompositor, ExtractedLayout, ExtractedMove, ExtractedNode,
    LayoutBox, LayoutFrame, NodeKind, PaintPhase, SceneReuseOverlay, ScrollOffset, StableNodeId,
    StickyEdgesSpec, VisualParent, VisualRole, WidgetFloatingOverlay, WidgetModalFrame,
    forms_stacking_context,
};

use super::geometry::AffineTransform;
use super::traits::SceneTraits;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct NodeMetaFlags(u32);

impl NodeMetaFlags {
    pub(super) const STYLE_VISIBLE: Self = Self(1 << 0);
    pub(super) const FOCUSED: Self = Self(1 << 1);
    pub(super) const IS_DOCUMENT: Self = Self(1 << 2);
    pub(super) const IS_TEXT_NODE: Self = Self(1 << 3);
    pub(super) const HAS_TEXT: Self = Self(1 << 4);
    pub(super) const HAS_CUSTOM_PAINT: Self = Self(1 << 5);
    pub(super) const HAS_CUSTOM_RENDER: Self = Self(1 << 6);
    pub(super) const HAS_WIDGET_PAINT: Self = Self(1 << 7);
    pub(super) const HAS_EXTENDED_COLOR_STYLE: Self = Self(1 << 8);
    pub(super) const OWN_CLIP: Self = Self(1 << 9);
    pub(super) const HAS_SCROLL_EDGE_FADE: Self = Self(1 << 10);
    pub(super) const HAS_SCROLLBAR_CHROME: Self = Self(1 << 11);
    pub(super) const FORMS_STACKING_CONTEXT: Self = Self(1 << 12);
    pub(super) const MAY_BE_DEST_GROUP: Self = Self(1 << 13);
    pub(super) const IS_INLINE_DISPLAY: Self = Self(1 << 14);
    pub(super) const CLIPS_DESCENDANTS: Self = Self(1 << 15);
    pub(super) const PLACES_NODE_TEXT: Self = Self(1 << 16);
    pub(super) const ROLE_TITLE_OR_TEXT_HOST: Self = Self(1 << 17);
    pub(super) const ROLE_TEXT_HOST: Self = Self(1 << 18);
    pub(super) const TEXT_V_CENTER: Self = Self(1 << 19);
    pub(super) const CONTENT_BOX_TURN: Self = Self(1 << 20);
    pub(super) const PAINTS_CUSTOM_RENDER: Self = Self(1 << 21);
    pub(super) const HAS_FILTER_NON_IDENTITY: Self = Self(1 << 22);
    pub(super) const FILTER_APPLIES_TO_LEAF: Self = Self(1 << 23);
    pub(super) const WIDE_FILTER_BLUR: Self = Self(1 << 24);
    pub(super) const ATOMIC_INLINE: Self = Self(1 << 25);
    pub(super) const BOX_VISIBLE: Self = Self(1 << 26);
    pub(super) const CUSTOM_PAINT_DEFAULT_OVER_CHILDREN: Self = Self(1 << 27);

    #[inline]
    pub(super) const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub(super) fn set(&mut self, flag: Self, on: bool) {
        if on {
            self.0 |= flag.0;
        } else {
            self.0 &= !flag.0;
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct TransformMeta {
    pub(super) transforms: Shared<TransformStyle>,
    pub(super) content_inset: [f32; 4],
    pub(super) scene_transforms: [AffineTransform; 2],
    pub(super) transforms_hash: u128,
}

impl TransformMeta {
    pub(super) fn fails_closed_3d_context(&self) -> bool {
        self.transforms.preserve_3d && self.transforms.transform_3d.is_none()
    }

    pub(super) fn has_css_perspective(&self) -> bool {
        self.transforms
            .css_perspective
            .is_some_and(|d| d.is_finite() && d > 1e-5)
    }

    pub(super) fn resolved_perspective_origin(&self, width: f32, height: f32) -> [f32; 2] {
        self.transforms
            .perspective_origin
            .unwrap_or_default()
            .resolve(width, height)
    }

    pub(super) fn resolved_transform_origin(&self, width: f32, height: f32) -> [f32; 2] {
        let origin = self.transforms.origin.unwrap_or_default();
        if !self.transforms.transform_box.uses_content_box() {
            return origin.resolve(width, height);
        }
        let [top, right, bottom, left] = self.content_inset;
        let content_w = (width - left - right).max(0.0);
        let content_h = (height - top - bottom).max(0.0);
        let [ox, oy] = origin.resolve(content_w, content_h);
        [left + ox, top + oy]
    }

    pub(super) fn world_scene_transform_with_perspective(
        &self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        parent_perspective: Option<ParentPerspective>,
    ) -> Option<([f32; 6], [f32; 2])> {
        let t = &*self.transforms;
        if t.transform.is_none() && t.transform_3d.is_none() {
            return None;
        }
        let [ox, oy] = self.resolved_transform_origin(width, height);
        if let Some(mat4) = t.transform_3d {
            let local_4x4 = mat4.around_origin(x, y, ox, oy);
            let composed = if let Some(pp) = parent_perspective
                && pp.distance.is_finite()
                && pp.distance > 1e-5
                && let Some(p_mat) = nana_ui_core::PaintMat4::perspective(pp.distance)
            {
                p_mat
                    .around_origin(0.0, 0.0, pp.origin[0], pp.origin[1])
                    .then(local_4x4)
            } else {
                local_4x4
            };
            return composed.planar_homography();
        }
        let transform = t.transform?;
        Some((transform.around_origin(x, y, ox, oy), [0.0, 0.0]))
    }
}

#[derive(Clone, Debug)]
pub(super) struct ClipMeta {
    pub(super) clip_path: Option<ClipPath>,
    pub(super) uniform_border_radius: Option<f32>,
    pub(super) paint_border_radii: Option<[LengthSpec; 4]>,
}

impl ClipMeta {
    pub(super) fn resolved_border_radii(&self, width: f32, height: f32) -> [f32; 4] {
        if let Some(specs) = self.paint_border_radii {
            specs.map(|spec| resolve_corner_radius(spec, width, height))
        } else {
            let uniform = self.uniform_border_radius.unwrap_or(0.0).max(0.0);
            [uniform; 4]
        }
    }
}

fn resolve_corner_radius(spec: LengthSpec, width: f32, height: f32) -> f32 {
    match spec {
        LengthSpec::Px(v) => v.max(0.0),
        LengthSpec::Percent(p) => {
            let horizontal = width.max(0.0) * p / 100.0;
            let vertical = height.max(0.0) * p / 100.0;
            let raw = horizontal.min(vertical).max(0.0);
            let max_corner = width.min(height).max(0.0) / 2.0;
            raw.min(max_corner)
        }
        other => other
            .resolve_px(Some(width.max(0.0)))
            .unwrap_or(0.0)
            .max(0.0),
    }
}

#[derive(Clone, Debug)]
pub(super) struct InsetShadowSpec {
    pub(super) elevation: ComponentElevation,
    pub(super) corner_radius: [f32; 4],
}

#[derive(Clone, Debug)]
pub(super) struct GroupMeta {
    pub(super) filter: Option<ColorFilter>,
    pub(super) own_surface_filter: Option<ColorFilter>,
    pub(super) inset_shadow: Option<InsetShadowSpec>,
    pub(super) scroll_edge_fade: Option<ScrollEdgeFade>,
}

#[derive(Clone, Debug)]
pub(super) struct StickyMeta {
    pub(super) edges: StickyEdgesSpec,
    pub(super) sticky_edges_hash: u128,
}

#[derive(Clone, Debug)]
pub(super) struct WidgetSceneMeta {
    pub(super) role: VisualRole,
    pub(super) floating_overlay: Option<WidgetFloatingOverlay>,
    pub(super) modal_frame: Option<WidgetModalFrame>,
    pub(super) presentation_pivot: Option<[f32; 2]>,
    pub(super) node_text_box: Option<LayoutBox>,
    pub(super) reuse_overlay: Option<SceneReuseOverlay>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct SceneNodeRareMeta {
    pub(super) visual_parent: Option<VisualParent>,
    pub(super) overlay_visual_parent: Option<VisualParent>,
    pub(super) transforms: Option<TransformMeta>,
    pub(super) clip: Option<ClipMeta>,
    pub(super) group: Option<GroupMeta>,
    pub(super) sticky: Option<StickyMeta>,
    pub(super) widget: Option<WidgetSceneMeta>,
    pub(super) compositor: Option<ExtractedCompositor>,
    pub(super) motion_shutter: f32,
}

/// Lightweight per-node scene record retained across frames.
#[derive(Clone, Debug)]
pub(crate) struct SceneNodeMeta {
    pub(super) id: StableNodeId,
    pub(super) parent: Option<StableNodeId>,
    pub(super) children: Arc<Vec<StableNodeId>>,
    pub(super) layout: LayoutBox,
    pub(super) local_layout: LayoutBox,
    pub(super) layout_frame: LayoutFrame,
    pub(super) scroll_offset: ScrollOffset,
    pub(super) extracted_layout: Option<ExtractedLayout>,
    pub(super) z_index: i32,
    pub(super) local_opacity: f32,
    pub(super) source_opacity: Option<f32>,
    pub(super) traits: SceneTraits,
    pub(super) flags: NodeMetaFlags,
    pub(super) position: PositionSpec,
    pub(super) overflow: (OverflowSpec, OverflowSpec),
    pub(super) mix_blend: MixBlendMode,
    pub(super) font_size: f32,
    pub(super) writing: WritingContext,
    pub(super) line_height: Option<LineHeightSpec>,
    pub(super) text_hash: u64,
    pub(super) group_style_hash: u128,
    pub(super) style_no_opacity_hash: u128,
    pub(super) non_placement_hash: u128,
    pub(super) slot_count: u16,
    pub(super) rare: Option<Box<SceneNodeRareMeta>>,
}

impl SceneNodeMeta {
    pub(super) fn from_extracted(node: &ExtractedNode) -> Self {
        let layout_style = node.source_style.layout.as_ref();
        let paint = &layout_style.paint;
        let traits = SceneTraits::of(node);

        let local_opacity = layout_style.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
        let has_text = node.text.as_ref().is_some_and(|t| !t.value.is_empty());
        let has_filter_non_identity = paint.filter.is_some_and(|f| !f.is_identity());
        let filter_applies_to_leaf = paint
            .filter
            .filter(|f| !f.is_identity())
            .is_some_and(|f| f.blur_radius > 0.0 || f.drop_shadow.is_some());
        let own_clip = layout_style.overflow_x.clips()
            || layout_style.overflow_y.clips()
            || paint.clip_path.is_some();
        let has_scroll_edge_fade = layout_style.overflow_y.clips()
            && paint
                .scroll_edge_fade
                .is_some_and(ScrollEdgeFade::is_active);
        let is_translucent = local_opacity > 0.0 && local_opacity < 1.0;
        let may_be_dest_group = is_translucent
            || has_filter_non_identity
            || !paint.mix_blend.is_normal()
            || has_scroll_edge_fade;

        let widget_paint = node.widget_paint.as_deref();
        let has_scrollbar_chrome =
            widget_paint.is_some_and(|w| w.role.contains(VisualRole::SCROLLBAR_CHROME));
        let clips_descendants =
            widget_paint.is_some_and(|w| w.role.contains(VisualRole::CLIPS_DESCENDANTS));
        let places_node_text = widget_paint.is_none_or(|w| w.places_node_text());
        let role_title_or_text_host = widget_paint.is_some_and(|w| {
            w.role
                .intersects(VisualRole::TITLE_TEXT.union(VisualRole::TEXT_HOST))
        });
        let role_text_host = widget_paint.is_some_and(|w| w.role.contains(VisualRole::TEXT_HOST));
        let paints_custom_render = widget_paint.is_some_and(|w| w.paints_custom_render());

        let has_extended_color_style = node.style.paint_colors.has_extended_srgb()
            || paint
                .filter
                .as_ref()
                .is_some_and(super::kinds::color_filter_has_extended_color)
            || paint
                .backdrop_filter
                .as_ref()
                .is_some_and(|bf| bf.saturate > 1.0 + 1.0e-3)
            || paint.box_shadows.iter().any(|s| s.color.is_extended_srgb());

        let mut flags = NodeMetaFlags::default();
        flags.set(NodeMetaFlags::STYLE_VISIBLE, node.style.visible);
        flags.set(NodeMetaFlags::FOCUSED, node.focused);
        flags.set(
            NodeMetaFlags::IS_DOCUMENT,
            matches!(node.kind.as_ref(), NodeKind::Document),
        );
        flags.set(
            NodeMetaFlags::IS_TEXT_NODE,
            matches!(node.kind.as_ref(), NodeKind::Text),
        );
        flags.set(NodeMetaFlags::HAS_TEXT, has_text);
        flags.set(NodeMetaFlags::HAS_CUSTOM_PAINT, node.custom_paint.is_some());
        flags.set(
            NodeMetaFlags::HAS_CUSTOM_RENDER,
            node.custom_render.is_some(),
        );
        flags.set(NodeMetaFlags::HAS_WIDGET_PAINT, widget_paint.is_some());
        flags.set(
            NodeMetaFlags::HAS_EXTENDED_COLOR_STYLE,
            has_extended_color_style,
        );
        flags.set(NodeMetaFlags::OWN_CLIP, own_clip);
        flags.set(NodeMetaFlags::HAS_SCROLL_EDGE_FADE, has_scroll_edge_fade);
        flags.set(NodeMetaFlags::HAS_SCROLLBAR_CHROME, has_scrollbar_chrome);
        flags.set(
            NodeMetaFlags::FORMS_STACKING_CONTEXT,
            forms_stacking_context(layout_style, node.z_index),
        );
        flags.set(NodeMetaFlags::MAY_BE_DEST_GROUP, may_be_dest_group);
        flags.set(
            NodeMetaFlags::IS_INLINE_DISPLAY,
            layout_style.display == Some(DisplaySpec::Inline),
        );
        flags.set(NodeMetaFlags::CLIPS_DESCENDANTS, clips_descendants);
        flags.set(NodeMetaFlags::PLACES_NODE_TEXT, places_node_text);
        flags.set(
            NodeMetaFlags::ROLE_TITLE_OR_TEXT_HOST,
            role_title_or_text_host,
        );
        flags.set(NodeMetaFlags::ROLE_TEXT_HOST, role_text_host);
        flags.set(
            NodeMetaFlags::TEXT_V_CENTER,
            matches!(
                node.source_style.text_vertical_alignment,
                nana_ui_scene_ir::TextVerticalAlignment::Center
            ),
        );
        flags.set(
            NodeMetaFlags::CONTENT_BOX_TURN,
            !layout_style.transforms.is_shared_default()
                && layout_style.transforms.transform_box.uses_content_box(),
        );
        flags.set(NodeMetaFlags::PAINTS_CUSTOM_RENDER, paints_custom_render);
        flags.set(
            NodeMetaFlags::HAS_FILTER_NON_IDENTITY,
            has_filter_non_identity,
        );
        flags.set(
            NodeMetaFlags::FILTER_APPLIES_TO_LEAF,
            filter_applies_to_leaf,
        );
        flags.set(NodeMetaFlags::WIDE_FILTER_BLUR, paint.wide_filter_blur);
        flags.set(
            NodeMetaFlags::ATOMIC_INLINE,
            node.extracted_layout.is_some_and(|l| l.atomic_inline),
        );
        flags.set(NodeMetaFlags::BOX_VISIBLE, node.style.box_visible);
        flags.set(
            NodeMetaFlags::CUSTOM_PAINT_DEFAULT_OVER_CHILDREN,
            node.custom_paint
                .as_deref()
                .is_some_and(|r| r.default_phase() == Some(PaintPhase::OverChildren)),
        );

        let transforms_meta = if !layout_style.transforms.is_shared_default() {
            let content_inset = if layout_style.transforms.transform_box.uses_content_box() {
                let border = layout_style.resolved_border_edges();
                let pad = layout_style.resolved_padding();
                [
                    border.top + pad.top,
                    border.right + pad.right,
                    border.bottom + pad.bottom,
                    border.left + pad.left,
                ]
            } else {
                [0.0; 4]
            };
            let scene_transforms = [false, true].map(|blocks_3d| {
                super::ancestors::node_scene_transform_style(
                    layout_style,
                    node.layout,
                    blocks_3d,
                    None,
                )
            });
            Some(TransformMeta {
                transforms: layout_style.transforms.clone(),
                content_inset,
                scene_transforms,
                transforms_hash: hash_transforms(&layout_style.transforms),
            })
        } else {
            None
        };

        let needs_clip_meta =
            own_clip || layout_style.border_radius.is_some() || paint.border_radii.is_some();
        let clip_meta = if needs_clip_meta && (own_clip || may_be_dest_group) {
            Some(ClipMeta {
                clip_path: paint.clip_path.clone(),
                uniform_border_radius: layout_style.border_radius,
                paint_border_radii: paint.border_radii,
            })
        } else {
            None
        };

        let inset_shadow = paint
            .box_shadows
            .iter()
            .copied()
            .find(|shadow| shadow.inset)
            .map(|shadow| InsetShadowSpec {
                elevation: ComponentElevation::from_box_shadow(shadow),
                corner_radius: super::component_text::surface_corner_radii(
                    layout_style,
                    node.layout.width,
                    node.layout.height,
                ),
            });
        let group_meta = if may_be_dest_group
            || paint.filter.is_some()
            || inset_shadow.is_some()
            || has_scroll_edge_fade
        {
            Some(GroupMeta {
                filter: paint.filter,
                own_surface_filter: paint.filter.filter(|f| !f.is_identity()),
                inset_shadow,
                scroll_edge_fade: paint.scroll_edge_fade,
            })
        } else {
            None
        };

        let sticky_meta = if layout_style.position == PositionSpec::Sticky {
            Some(StickyMeta {
                edges: StickyEdgesSpec::from_layout_style(layout_style),
                sticky_edges_hash: hash_sticky_edges(layout_style),
            })
        } else {
            None
        };

        let widget_meta = widget_paint.map(|w| {
            let reuse_overlay = match w.floating_overlay.as_ref().map(|o| o.kind) {
                Some(nana_ui_scene_ir::WidgetFloatingOverlayKind::AttachedPopup) => Some(
                    SceneReuseOverlay::AttachedPopupSurface(w.attached_popup_surface()),
                ),
                Some(nana_ui_scene_ir::WidgetFloatingOverlayKind::EditorPopup) => Some(
                    SceneReuseOverlay::EditorPopupPanels(w.editor_popup_panels()),
                ),
                _ => None,
            };
            WidgetSceneMeta {
                role: w.role,
                floating_overlay: w.floating_overlay,
                modal_frame: w.modal_frame,
                presentation_pivot: w.presentation_pivot,
                node_text_box: w.node_text_box(),
                reuse_overlay,
            }
        });

        let compositor_meta = (!node.compositor.bindings.is_empty()
            || node.compositor.request_layer)
            .then(|| node.compositor.clone());
        let motion_shutter = if paint.motion_shutter.is_nan() || paint.motion_shutter <= 0.0 {
            0.0
        } else {
            paint.motion_shutter
        };

        let needs_rare = node.visual_parent.is_some()
            || node.overlay_visual_parent.is_some()
            || transforms_meta.is_some()
            || clip_meta.is_some()
            || group_meta.is_some()
            || sticky_meta.is_some()
            || widget_meta.is_some()
            || compositor_meta.is_some()
            || motion_shutter > 0.0;

        let rare = needs_rare.then(|| {
            Box::new(SceneNodeRareMeta {
                visual_parent: node.visual_parent,
                overlay_visual_parent: node.overlay_visual_parent,
                transforms: transforms_meta,
                clip: clip_meta,
                group: group_meta,
                sticky: sticky_meta,
                widget: widget_meta,
                compositor: compositor_meta,
                motion_shutter,
            })
        });

        let text_hash = node
            .text
            .as_ref()
            .filter(|t| !t.value.is_empty())
            .map_or(0, |t| hash_str_64(&t.value));

        let style_no_opacity_hash = hash_layout_style_no_opacity(layout_style);
        let group_style_hash = hash_group_style(layout_style);
        let non_placement_hash = hash_extracted_non_placement(node);

        Self {
            id: node.id,
            parent: node.parent,
            children: Arc::clone(&node.children),
            layout: node.layout,
            local_layout: node.local_layout,
            layout_frame: node.layout_frame,
            scroll_offset: node.scroll_offset,
            extracted_layout: node.extracted_layout,
            z_index: node.z_index,
            local_opacity,
            source_opacity: layout_style.opacity,
            traits,
            flags,
            position: layout_style.position,
            overflow: (layout_style.overflow_x, layout_style.overflow_y),
            mix_blend: paint.mix_blend,
            font_size: node.style.font_size,
            writing: node.style.writing_context(),
            line_height: node.style.line_height,
            text_hash,
            group_style_hash,
            style_no_opacity_hash,
            non_placement_hash,
            slot_count: 0,
            rare,
        }
    }

    #[inline]
    pub(super) fn traits(&self) -> SceneTraits {
        self.traits
    }

    pub(super) fn apply_move(&mut self, moved: &ExtractedMove) {
        self.local_layout = moved.local_layout;
        self.layout_frame = moved.layout_frame;
        self.extracted_layout = moved.extracted_layout;
        self.layout.width = moved.layout.width;
        self.layout.height = moved.layout.height;
        self.flags.set(
            NodeMetaFlags::ATOMIC_INLINE,
            moved.extracted_layout.is_some_and(|l| l.atomic_inline),
        );
        self.traits = self
            .traits
            .with_move(self.position, moved.extracted_layout, self.parent);
    }

    #[inline]
    pub(super) fn visual_parent(&self) -> Option<VisualParent> {
        self.rare.as_ref().and_then(|r| r.visual_parent)
    }

    #[inline]
    pub(super) fn overlay_visual_parent(&self) -> Option<VisualParent> {
        self.rare.as_ref().and_then(|r| r.overlay_visual_parent)
    }

    #[inline]
    pub(super) fn transforms(&self) -> Option<&TransformMeta> {
        self.rare.as_ref().and_then(|r| r.transforms.as_ref())
    }

    #[inline]
    pub(super) fn clip_meta(&self) -> Option<&ClipMeta> {
        self.rare.as_ref().and_then(|r| r.clip.as_ref())
    }

    #[inline]
    pub(super) fn group_meta(&self) -> Option<&GroupMeta> {
        self.rare.as_ref().and_then(|r| r.group.as_ref())
    }

    #[inline]
    pub(super) fn sticky_meta(&self) -> Option<&StickyMeta> {
        self.rare.as_ref().and_then(|r| r.sticky.as_ref())
    }

    #[inline]
    pub(super) fn widget_meta(&self) -> Option<&WidgetSceneMeta> {
        self.rare.as_ref().and_then(|r| r.widget.as_ref())
    }

    #[inline]
    pub(super) fn compositor_meta(&self) -> Option<&ExtractedCompositor> {
        self.rare.as_ref().and_then(|r| r.compositor.as_ref())
    }

    #[inline]
    pub(super) fn motion_shutter(&self) -> f32 {
        self.rare.as_ref().map_or(0.0, |r| r.motion_shutter)
    }

    #[inline]
    pub(super) fn reuse_overlay(&self) -> Option<SceneReuseOverlay> {
        self.widget_meta().and_then(|w| w.reuse_overlay)
    }

    #[inline]
    pub(super) fn has_custom_paint(&self) -> bool {
        self.flags.contains(NodeMetaFlags::HAS_CUSTOM_PAINT)
    }

    #[inline]
    pub(super) fn style_visible(&self) -> bool {
        self.flags.contains(NodeMetaFlags::STYLE_VISIBLE)
    }

    pub(super) fn resolved_transform_origin(&self, width: f32, height: f32) -> [f32; 2] {
        self.transforms().map_or_else(
            || TransformOrigin::default().resolve(width, height),
            |t| t.resolved_transform_origin(width, height),
        )
    }
}

/// How a retained primitive reconstructs its clips from ancestor clips without
/// keeping an [`ExtractedNode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ClipMode {
    /// Starts with `parent_clips`, then retains its own overflow / clip-path / op clips.
    Parent,
    /// Starts with `[]` (triggered floating overlay surface).
    Empty,
}

/// How a retained primitive derives its opacity when re-projected without re-extraction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum OpacityMode {
    /// Uses node's `opacity` (`parent_opacity` if isolating group else `parent_opacity * local_opacity`) times `scale`.
    Node { scale: f32 },
    /// Triggered overlay surface op: `overlay_visual_opacity * scale`.
    OverlaySurface { scale: f32 },
    /// Attached/editor popup floating overlay op: `local_opacity * overlay_visual_opacity * scale`.
    OverlayAttached { scale: f32 },
}

/// How a retained primitive derives its `z_index` when re-projected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ZMode {
    Node {
        offset: i32,
        min: Option<i32>,
    },
    Overlay {
        offset: i32,
        min: Option<i32>,
        base: OverlayZBase,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OverlayZBase {
    TriggeredSurface,
    AttachedPopup,
}

/// Rare reprojection payload for primitives whose geometry itself depends on
/// placement or painter `draw_default()` transforms.
#[derive(Clone, Debug)]
pub(super) struct PrimitiveExtraReproject {
    pub(super) snap_hairline: Option<[f32; 4]>,
    pub(super) align_text_geometric_extent: Option<(f32, f32)>,
    pub(super) custom_local_affine: Option<(nana_ui_scene_ir::Affine, [f32; 2])>,
    pub(super) custom_default_affine: Option<(nana_ui_scene_ir::Affine, [f32; 2])>,
}

/// Compact reprojection instructions attached to every [`super::RetainedPrimitive`]
/// so `UiScene` can update retained descendants in-place without retaining
/// [`ExtractedNode`].
#[derive(Clone, Debug)]
pub(super) struct PrimitiveReproject {
    pub(super) clip_mode: ClipMode,
    pub(super) opacity_mode: OpacityMode,
    pub(super) z_mode: ZMode,
    pub(super) is_surface_quad: bool,
    pub(super) is_glyph_object: bool,
    pub(super) extra: Option<Box<PrimitiveExtraReproject>>,
}

impl Default for PrimitiveReproject {
    fn default() -> Self {
        Self {
            clip_mode: ClipMode::Parent,
            opacity_mode: OpacityMode::Node { scale: 1.0 },
            z_mode: ZMode::Node {
                offset: 0,
                min: None,
            },
            is_surface_quad: false,
            is_glyph_object: false,
            extra: None,
        }
    }
}

/// Suppressed primitives for a `style.visible == true && local_opacity > 0.0` node
/// currently hidden by ancestor `opacity <= 0.0`, `inside_ancestor_glyph`, or
/// `self_backface_hidden`.
#[derive(Clone, Debug, Default)]
pub(super) struct SuppressedNode {
    pub(super) primitives: Vec<super::RetainedPrimitive>,
}

// --- Fast deterministic 128-bit structural hashing ---

#[derive(Clone, Copy)]
struct HashAcc(u64, u64);

impl HashAcc {
    const fn new() -> Self {
        Self(0x9e37_79b9_7f4a_7c15, 0xbf58_476d_1ce4_e5b9)
    }

    #[inline]
    fn mix(&mut self, v: u64) {
        self.0 = (self.0 ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.0 = self.0.rotate_left(27);
        self.1 = (self.1 ^ v.rotate_left(13)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        self.1 = self.1.rotate_left(31);
    }

    #[inline]
    fn u8(&mut self, v: u8) {
        self.mix(u64::from(v));
    }

    #[inline]
    fn bool(&mut self, v: bool) {
        self.mix(u64::from(v));
    }

    #[inline]
    fn u32(&mut self, v: u32) {
        self.mix(u64::from(v));
    }

    #[inline]
    fn f32(&mut self, v: f32) {
        let bits = if v == 0.0 { 0u32 } else { v.to_bits() };
        self.mix(u64::from(bits));
    }

    #[inline]
    fn bytes(&mut self, data: &[u8]) {
        self.mix(data.len() as u64);
        for chunk in data.chunks(8) {
            let mut buf = [0u8; 8];
            buf[..chunk.len()].copy_from_slice(chunk);
            self.mix(u64::from_le_bytes(buf));
        }
    }

    #[inline]
    fn debug<T: std::fmt::Debug>(&mut self, value: &T) {
        let _ = write!(self, "{value:?}");
        self.u8(0xff);
    }

    #[inline]
    const fn finish(self) -> u128 {
        ((self.0 as u128) << 64) | (self.1 as u128)
    }
}

impl std::fmt::Write for HashAcc {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.bytes(s.as_bytes());
        Ok(())
    }
}

fn hash_str_64(s: &str) -> u64 {
    let mut h = HashAcc::new();
    h.bytes(s.as_bytes());
    h.0 ^ h.1
}

fn hash_transforms(transforms: &Shared<TransformStyle>) -> u128 {
    let mut h = HashAcc::new();
    if transforms.is_shared_default() {
        h.u8(0);
    } else {
        h.u8(1);
        h.debug(&**transforms);
    }
    h.finish()
}

fn hash_group_style(style: &LayoutStyle) -> u128 {
    let mut h = HashAcc::new();
    let paint = &style.paint;
    h.debug(&style.overflow_x);
    h.debug(&style.overflow_y);
    if let Some(r) = style.border_radius {
        h.u8(1);
        h.f32(r);
    } else {
        h.u8(0);
    }
    if let Some(w) = style.border_width {
        h.u8(1);
        h.f32(w);
    } else {
        h.u8(0);
    }
    h.debug(&style.border_sides);
    if let Some(radii) = &paint.border_radii {
        h.u8(1);
        h.debug(radii);
    } else {
        h.u8(0);
    }
    if let Some(filter) = &paint.filter {
        h.u8(1);
        h.debug(filter);
    } else {
        h.u8(0);
    }
    h.bool(paint.wide_filter_blur);
    h.debug(&paint.mix_blend);
    if let Some(cp) = &paint.clip_path {
        h.u8(1);
        h.debug(cp);
    } else {
        h.u8(0);
    }
    if paint.box_shadows.is_empty() {
        h.u8(0);
    } else {
        h.u8(1);
        h.debug(&paint.box_shadows);
    }
    if let Some(fade) = &paint.scroll_edge_fade {
        h.u8(1);
        h.debug(fade);
    } else {
        h.u8(0);
    }
    h.finish()
}

fn hash_sticky_edges(style: &LayoutStyle) -> u128 {
    let mut h = HashAcc::new();
    h.debug(&style.offset_top);
    h.debug(&style.offset_right);
    h.debug(&style.offset_bottom);
    h.debug(&style.offset_left);
    h.debug(&style.margin);
    h.debug(&style.margin_top);
    h.debug(&style.margin_right);
    h.debug(&style.margin_bottom);
    h.debug(&style.margin_left);
    if style.logical_edges.is_shared_default() {
        h.u8(0);
    } else {
        h.u8(1);
        h.debug(&*style.logical_edges);
    }
    h.finish()
}

pub(super) fn hash_layout_style_no_opacity(style: &LayoutStyle) -> u128 {
    let mut h = HashAcc::new();
    macro_rules! hash_schema {
        (
            $style_ref:ident, $h:ident;
            top { $([$top_var:ident => $top_field:ident : $top_ty:ty, ($($top_chg:tt)*), $top_sample:expr]),* $(,)? }
            groups {
                $(
                    group $group:ident : $group_ty:ty, $mode:ident($mode_arg:ident) {
                        fields { $($gf:tt)* }
                        nested { $($gn:tt)* }
                    }
                )*
            }
        ) => {{
            let LayoutStyle { $($top_field,)* $($group,)* } = $style_ref;
            $(
                if stringify!($top_field) != "opacity" {
                    $h.debug($top_field);
                }
            )*
            $(
                if $group.is_shared_default() {
                    $h.u8(0);
                } else {
                    $h.u8(1);
                    $h.debug(&**$group);
                }
            )*
        }};
    }
    nana_ui_core::with_layout_schema!(hash_schema; style, h);
    h.finish()
}

pub(super) fn hash_extracted_non_placement(node: &ExtractedNode) -> u128 {
    let mut h = HashAcc::new();
    h.mix(node.id.get());
    h.debug(&*node.kind);
    h.mix(node.parent.map_or(0, StableNodeId::get));
    h.debug(&node.visual_parent);
    h.debug(&node.overlay_visual_parent);
    h.f32(node.scroll_offset.x);
    h.f32(node.scroll_offset.y);
    // `source_style` (including opacity)
    if *node.source_style.layout == LayoutStyle::default() {
        h.u8(0);
    } else {
        h.u8(1);
        h.debug(&node.source_style);
    }
    h.debug(&*node.style);
    if let Some(t) = &node.text {
        h.u8(1);
        h.debug(t);
    } else {
        h.u8(0);
    }
    if let Some(tm) = &node.text_metrics {
        h.u8(1);
        h.debug(tm);
    } else {
        h.u8(0);
    }
    if let Some(tl) = &node.text_layout {
        h.u8(1);
        h.debug(tl);
    } else {
        h.u8(0);
    }
    h.bool(node.text_preserve_lines);
    h.u32(node.z_index as u32);
    h.bool(node.focused);
    h.bool(node.editable);
    if !node.text_spans.is_empty() {
        h.u8(1);
        h.debug(&node.text_spans);
    } else {
        h.u8(0);
    }
    if let Some(rt) = &node.rich_text {
        h.u8(1);
        h.debug(rt);
    } else {
        h.u8(0);
    }
    if let Some(re) = &node.rich_editor {
        h.u8(1);
        h.debug(re);
    } else {
        h.u8(0);
    }
    if let Some(gp) = &node.glyph_presentation {
        h.u8(1);
        h.debug(gp);
    } else {
        h.u8(0);
    }
    h.debug(&node.chrome_radii);
    if let Some(cr) = &node.custom_render {
        h.u8(1);
        h.debug(cr);
    } else {
        h.u8(0);
    }
    if let Some(dh) = &node.drop_hover {
        h.u8(1);
        h.debug(dh);
    } else {
        h.u8(0);
    }
    if !node.document_text_selection.is_empty() {
        h.u8(1);
        h.debug(&node.document_text_selection);
    } else {
        h.u8(0);
    }
    for c in node.document_text_selection_color {
        h.f32(c);
    }
    if !node.compositor.bindings.is_empty() || node.compositor.request_layer {
        h.u8(1);
        h.debug(&node.compositor);
    } else {
        h.u8(0);
    }
    if let Some(cp) = &node.custom_paint {
        h.u8(1);
        h.debug(cp);
    } else {
        h.u8(0);
    }
    if let Some(wp) = &node.widget_paint {
        h.u8(1);
        h.debug(wp);
    } else {
        h.u8(0);
    }
    h.finish()
}
