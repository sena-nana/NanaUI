//! Where a box stands: its page and local boxes, frames, scroll offsets and extents.

use super::*;

impl UiWorld {
    /// Geometry from the published canonical layout result.
    ///
    /// Projection code uses this accessor so it cannot render, hit-test, or
    /// expose a retained box that has not been committed to a result yet.
    pub fn canonical_layout_box(&self, id: StableNodeId) -> Option<LayoutBox> {
        let meta = self.published_layout_meta(id)?;
        let [x, y] = self.layout_origin(id)?;
        Some(LayoutBox {
            x,
            y,
            width: meta.width,
            height: meta.height,
        })
    }

    /// The box layout last wrote for `id`: what interaction maps pointers
    /// against and components size themselves by. Unlike
    /// [`Self::canonical_layout_box`] it does not wait for the next
    /// publication after a change, so a press between a write and the next
    /// layout still lands.
    pub(crate) fn component_layout_box(&self, id: StableNodeId) -> Option<LayoutBox> {
        self.nodes
            .get(id)
            .map(|record| self.record_layout_box(id, record))
    }

    /// `record`'s box on the page; see [`Self::layout_origin`].
    pub(super) fn record_layout_box(&self, id: StableNodeId, record: &NodeRecord) -> LayoutBox {
        let [x, y] = self.record_layout_origin(id, record);
        LayoutBox {
            x,
            y,
            ..self.nodes.local_layout(id)
        }
    }

    /// The box layout last wrote for `id`, measured from the origin of its
    /// [`Self::layout_frame`]: what stays put when a box above it moves.
    /// [`Self::layout_box`] is the frame's document origin plus this.
    pub fn local_layout_box(&self, id: StableNodeId) -> Option<LayoutBox> {
        self.nodes.contains(id).then(|| self.nodes.local_layout(id))
    }

    /// What `id`'s [`Self::local_layout_box`] is measured from.
    pub fn layout_frame(&self, id: StableNodeId) -> Option<crate::LayoutFrame> {
        self.nodes.contains(id).then(|| self.nodes.layout_frame(id))
    }

    #[inline]
    pub(crate) fn resolved_palette_epoch(&self) -> u32 {
        (self.palette_epoch as u32).max(1)
    }

    /// The node whose border-box origin `id`'s local box is measured
    /// from; `None` for the page's.
    pub(super) fn frame_node(&self, id: StableNodeId, record: &NodeRecord) -> Option<StableNodeId> {
        match self.nodes.layout_frame(id) {
            crate::LayoutFrame::Parent => record.hierarchy.parent,
            crate::LayoutFrame::Block(block) => Some(block),
            crate::LayoutFrame::Page => None,
        }
    }

    pub(crate) fn frame_node_of(&self, id: StableNodeId) -> Option<StableNodeId> {
        let record = self.nodes.get(id)?;
        self.frame_node(id, record)
    }

    /// Where `id`'s border box stands on the page: its local origin and its
    /// frames' summed from the top down, one axis at a time, so a box under
    /// one that moved is the sum a fresh layout gives. O(depth).
    pub(crate) fn layout_origin(&self, id: StableNodeId) -> Option<[f32; 2]> {
        self.layout_origin_in(id, self.invalidation.geometry_frame.get())
    }

    pub(crate) fn layout_origin_in(
        &self,
        id: StableNodeId,
        frame_id: Option<StableNodeId>,
    ) -> Option<[f32; 2]> {
        self.nodes
            .get(id)
            .map(|record| self.record_layout_origin_in(id, record, frame_id))
    }

    /// The frame layout measures `id`'s box from, read off the styles as
    /// the clip chain reads them ([`Self::clip_position`]): the page for a
    /// `fixed` box and a triggered menu's items, an absolute box's
    /// containing block, and the parent otherwise. A document box written
    /// from outside is kept in it.
    pub(crate) fn layout_frame_from_styles(&self, id: StableNodeId) -> crate::LayoutFrame {
        let parent = self.parent_id(id);
        match self.clip_position(id) {
            PositionSpec::Fixed => return crate::LayoutFrame::Page,
            PositionSpec::Absolute => {}
            _ => return crate::LayoutFrame::Parent,
        }
        let mut ancestor = parent;
        while let Some(block) = ancestor {
            if self.is_document_node(block) {
                break;
            }
            if self.clip_position(block).establishes_containing_block() {
                return if Some(block) == parent {
                    crate::LayoutFrame::Parent
                } else {
                    crate::LayoutFrame::Block(block)
                };
            }
            ancestor = self.parent_id(block);
        }
        crate::LayoutFrame::Page
    }

    /// Where `frame`'s origin stands on the page, for `record`'s box.
    pub(super) fn frame_origin_of(
        &self,
        record: &NodeRecord,
        frame: crate::LayoutFrame,
    ) -> [f32; 2] {
        let node = match frame {
            crate::LayoutFrame::Parent => record.hierarchy.parent,
            crate::LayoutFrame::Block(block) => Some(block),
            crate::LayoutFrame::Page => None,
        };
        node.and_then(|node| self.layout_origin(node))
            .unwrap_or([0.0, 0.0])
    }

    pub(super) fn record_layout_origin(&self, id: StableNodeId, record: &NodeRecord) -> [f32; 2] {
        self.record_layout_origin_in(id, record, self.invalidation.geometry_frame.get())
    }

    pub(super) fn record_layout_origin_in(
        &self,
        id: StableNodeId,
        record: &NodeRecord,
        frame_id: Option<StableNodeId>,
    ) -> [f32; 2] {
        if let Some(origin) = self.remembered_page_origin(id, record, frame_id) {
            #[cfg(any(test, feature = "layout-verify"))]
            {
                #[cfg(test)]
                let walked = page_origins::steps::uncounted(|| {
                    self.walked_layout_origin_in(id, record, frame_id)
                });
                #[cfg(not(test))]
                let walked = self.walked_layout_origin_in(id, record, frame_id);
                assert!(
                    origin[0].to_bits() == walked[0].to_bits()
                        && origin[1].to_bits() == walked[1].to_bits(),
                    "a remembered page origin {origin:?} is the walked one {walked:?}"
                );
            }
            return origin;
        }
        self.walked_layout_origin_in(id, record, frame_id)
    }

    /// [`Self::record_layout_origin_in`], every frame walked.
    pub(super) fn walked_layout_origin_in(
        &self,
        id: StableNodeId,
        record: &NodeRecord,
        frame_id: Option<StableNodeId>,
    ) -> [f32; 2] {
        // Deriving a component's geometry in its own coordinates: a chain
        // through that node starts at its origin.
        let frame = frame_id.and_then(|frame| self.nodes.get(frame));
        // Most chains are shallow: their locals stay on the stack.
        const INLINE: usize = 48;
        let mut inline = [[0.0f32; 2]; INLINE];
        let mut spilled: Vec<[f32; 2]> = Vec::new();
        let mut len = 0usize;
        let mut cursor_id = id;
        let mut cursor = Some(record);
        let mut reached = frame.is_none();
        while let Some(node) = cursor {
            #[cfg(test)]
            page_origins::steps::step(page_origins::steps::Walk::PageOrigin);
            if frame_id == Some(cursor_id) {
                reached = true;
                break;
            }
            if matches!(node.kind.as_ref(), NodeKind::Document) {
                break;
            }
            let local_box = self.nodes.local_layout(cursor_id);
            let local = [local_box.x, local_box.y];
            if len < INLINE {
                inline[len] = local;
            } else {
                if spilled.is_empty() {
                    spilled.extend_from_slice(&inline);
                }
                spilled.push(local);
            }
            len += 1;
            if let Some(next_id) = self.frame_node(cursor_id, node) {
                cursor_id = next_id;
                cursor = self.nodes.get(next_id);
            } else {
                cursor = None;
            }
        }
        let chain = if spilled.is_empty() {
            &inline[..len]
        } else {
            spilled.as_slice()
        };
        let mut rest = chain.iter().rev();
        let origin = match rest.next() {
            Some(&top) => rest.fold(top, |[x, y], [dx, dy]| [x + dx, y + dy]),
            None => [0.0, 0.0],
        };
        if reached {
            return origin;
        }
        // A box outside the node whose geometry is being derived: on the
        // page, and so measured from that node's page origin.
        self.invalidation.geometry_read_page.set(true);
        let frame_id = frame_id.expect("unreached only under a frame");
        let frame = frame.expect("unreached only under a frame");
        let [fx, fy] = self.record_layout_origin_in(frame_id, frame, None);
        [origin[0] - fx, origin[1] - fy]
    }

    pub(super) fn local_widget_paint(
        &self,
        id: StableNodeId,
        visual: &crate::WidgetVisualHandle,
        style: &ComputedStyle,
    ) -> Option<Arc<crate::WidgetPaintOutput>> {
        if visual.is(crate::VisualRole::READS_PAGE) {
            return self.page_widget_paint(id, visual, style);
        }
        let previous = self.invalidation.geometry_frame.replace(Some(id));
        let read_before = self.invalidation.geometry_read_page.replace(false);
        let paint = self.derive_widget_paint(id, visual, style);
        let read_page = self.invalidation.geometry_read_page.replace(read_before);
        self.invalidation.geometry_frame.set(previous);
        debug_assert!(
            !read_page,
            "{id:?}: {visual:?} derives its geometry from the page; list it in \
             `VisualRole::READS_PAGE`"
        );
        paint.map(Arc::new)
    }

    pub(super) fn page_widget_paint(
        &self,
        id: StableNodeId,
        visual: &crate::WidgetVisualHandle,
        style: &ComputedStyle,
    ) -> Option<Arc<crate::WidgetPaintOutput>> {
        let previous = self.invalidation.geometry_frame.replace(None);
        if previous.is_some() {
            self.invalidation.geometry_read_page.set(true);
        }
        let paint = self.derive_widget_paint(id, visual, style);
        self.invalidation.geometry_frame.set(previous);
        paint.map(Arc::new)
    }

    pub(super) fn derive_widget_paint(
        &self,
        id: StableNodeId,
        visual: &crate::WidgetVisualHandle,
        style: &ComputedStyle,
    ) -> Option<crate::WidgetPaintOutput> {
        let style_model = self.node_style_model(id);
        let node_theme = self.node_theme(id);
        let bounds = self.component_layout_box(id)?;
        let mut source_style = NodeStyle::clone(&self.nodes.get(id)?.style);
        source_style.layout = Arc::clone(&self.record(id).resolved_layout);
        let content = self.component_content_box(id)?;
        let chrome_radii =
            nana_ui_core::ChromeRadii::resolve(style_model.metrics, *node_theme.recipes().shape());
        let ctx = crate::WidgetPaintCtx {
            id,
            world: self,
            bounds,
            content,
            style,
            source_style: &source_style,
            style_model,
            theme: node_theme,
            chrome_radii,
        };
        Some(visual.paint(&ctx))
    }

    /// The node's retained box: [`Self::component_layout_box`] under the name
    /// most callers use.
    pub fn layout_box(&self, id: StableNodeId) -> Option<LayoutBox> {
        self.component_layout_box(id)
    }

    /// Where `id` is scrolled: the offset last set, except that a multiline
    /// editor reports where it is drawn — that request clamped to its value
    /// and, while focused, moved to show the caret.
    pub fn scroll_offset(&self, id: StableNodeId) -> Option<ScrollOffset> {
        let _ = self.nodes.get(id)?;
        if let Some(offset) = self.rich_editor_scroll_offset(id) {
            return Some(offset);
        }
        if self.nodes.accessibility(id).multiline
            && let Some(frame) = self.editor_frame(id)
        {
            return Some(frame.scroll_offset());
        }
        Some(self.nodes.scroll_offset(id))
    }

    /// The scrolling area a scroll offset is clamped to. A multiline text
    /// editor's follows its shaped value, so it is always current; every
    /// other container's is the one last published for it.
    /// The offset last set on `id`, which a multiline editor is drawn from.
    pub(crate) fn scroll_request(&self, id: StableNodeId) -> Option<ScrollOffset> {
        self.nodes
            .contains(id)
            .then(|| self.nodes.scroll_offset(id))
    }

    pub fn scroll_metrics(&self, id: StableNodeId) -> Option<ScrollMetrics> {
        self.text_scroll_metrics(id)
            .or_else(|| self.nodes.scroll_metrics(id).copied())
    }

    /// A box styled `overflow: auto | scroll`, or a `ScrollView` (its
    /// scrollbar visual) whatever chrome restyled its overflow — a workspace
    /// region borrowing it as its surface, say.
    pub(crate) fn is_scroll_container(&self, id: StableNodeId) -> bool {
        let scrolls = self.nodes.get(id).is_some_and(|record| {
            record.style.layout.overflow_x.scrolls() || record.style.layout.overflow_y.scrolls()
        });
        scrolls
            || (self.nodes.has_widget_visuals()
                && self
                    .nodes
                    .widget_visual(id)
                    .is_some_and(|w| w.is(crate::VisualRole::SCROLL_CONTAINER)))
    }

    /// The axes (`[horizontal, vertical]`) on which `id` keeps what
    /// overflows inside it out of the scrolling area of a scroll container
    /// above it, which then counts only `id`'s own box on that axis. CSS
    /// scrollable overflow stops at the nearest clipping box the same way: a
    /// scroll container keeps both axes (CSS makes it clip both), another box
    /// the axis `overflow: hidden` clips.
    pub fn overflow_contained_axes(&self, id: StableNodeId) -> [bool; 2] {
        self.nodes.get(id).map_or([false; 2], |record| {
            overflow_contained_axes(&record.style.layout, self.nodes.widget_visual(id))
        })
    }

    /// The scrolling area of `id`'s laid-out box over the boxes under it
    /// that reach it (see [`Self::overflow_contained_axes`]).
    pub(crate) fn layout_scroll_metrics(&self, id: StableNodeId) -> Option<ScrollMetrics> {
        // Both from the box's own origin: the area does not move with it.
        let viewport = self.local_layout_box(id).map(|bounds| LayoutBox {
            x: 0.0,
            y: 0.0,
            ..bounds
        })?;
        if viewport.width <= 0.0 || viewport.height <= 0.0 {
            return None;
        }
        let extent = self.scroll_content_extent_local(id);
        Some(ScrollMetrics::scrolling_area(
            viewport,
            [extent.left, extent.top, extent.right, extent.bottom],
            self.scroll_far_start_axes(id),
        ))
    }

    /// Which page axes of scroll container `id` start at the right / bottom
    /// (`[horizontal, vertical]`), where its scroll origin then sits: an RTL
    /// inline axis, `vertical-rl`'s block axis, a `*-reverse` flex main axis.
    pub fn scroll_far_start_axes(&self, id: StableNodeId) -> [bool; 2] {
        crate::layout_engine::far_start_axes(self, id)
    }

    /// Clamp to the scrolling area. A container nothing has published
    /// metrics for yet is measured here, so its range is never guessed; one
    /// with no laid-out box has nothing to scroll past its origin.
    pub fn clamp_scroll_offset(&self, id: StableNodeId, offset: ScrollOffset) -> ScrollOffset {
        let measured = || {
            self.is_scroll_container(id)
                .then(|| self.layout_scroll_metrics(id))
                .flatten()
        };
        match self.scroll_metrics(id).or_else(measured) {
            Some(metrics) => metrics.clamp(offset),
            None => ScrollOffset {
                x: offset.x.max(0.0),
                y: offset.y.max(0.0),
            },
        }
    }
}
