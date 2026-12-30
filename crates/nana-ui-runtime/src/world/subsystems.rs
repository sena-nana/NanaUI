//! Cohesive state subsystems partitioned out of [`super::UiWorld`].

use super::*;

/// Retained tree topology, detachment, retirement, and per-component indexes.
#[derive(Default)]
pub(in crate::world) struct WorldTree {
    pub(in crate::world) retired: RetiredIds,
    /// Last applied presence flags per entity, so park/remove/despawn can
    /// decrement without double-counting.
    pub(in crate::world) presence_flags: HashMap<StableNodeId, PresenceFlags, BuildIdHasher>,
    /// Subtree roots detached by Remove or Park.
    pub(in crate::world) detached: HashSet<StableNodeId, BuildIdHasher>,
    /// The `detached` roots that are still `Mounted`.
    pub(in crate::world) detached_mounted: HashSet<StableNodeId, BuildIdHasher>,
    /// Live roots per document: `parent.is_none()` and `presence_live`.
    pub(in crate::world) live_document_roots:
        HashMap<DocumentId, BTreeSet<StableNodeId>, BuildIdHasher>,
    /// Live nodes grouped by the component that created them.
    pub(in crate::world) nodes_by_component: HashMap<ComponentTypeId, NodeSet>,
    pub(in crate::world) spawned_since_drain: usize,
    pub(in crate::world) despawned_since_drain: usize,
    /// Children already taken out of a parent's list in one removal run.
    pub(in crate::world) unlinked_ahead: NodeSet,
    /// Parents whose children still need numbering once the apply loop ends.
    pub(in crate::world) renumber_later: Option<NodeMap<(usize, usize)>>,
    /// Parents whose child list changed since the last drain.
    pub(in crate::world) structural_change_parents: Vec<StableNodeId>,
    #[cfg(test)]
    pub(in crate::world) block_read_steps: u64,
    #[cfg(test)]
    pub(in crate::world) children_numbered: u64,
    #[cfg(test)]
    pub(in crate::world) child_list_steps: u64,
}

/// Dirty flags, layout invalidation causes, style resolution caches, paint
/// recordings, theme runtime, and work counters.
pub(in crate::world) struct WorldInvalidation {
    pub(in crate::world) dirty_entities: HashSet<StableNodeId, BuildIdHasher>,
    pub(in crate::world) pending_layout_invalidations: NodeMap<LayoutInvalidation>,
    pub(in crate::world) pending_work_revision: u64,
    pub(in crate::world) pending_render_removals: Vec<StableNodeId>,
    pub(in crate::world) pending_accessibility_removals: Vec<StableNodeId>,
    pub(in crate::world) paint_recordings: RefCell<crate::NodeMap<PaintCacheEntry>>,
    pub(in crate::world) anchor_memo: RefCell<Option<crate::NodeMap<AnchorPair>>>,
    /// Per-node auxiliary custom paint caches keyed by tag `TypeId`.
    pub(in crate::world) widget_paint_recordings:
        RefCell<crate::NodeMap<Vec<(std::any::TypeId, PaintCacheEntry)>>>,
    /// Ephemeral world-level caches (theme/presenter scoped), keyed by cache type.
    pub(in crate::world) caches: RefCell<HashMap<std::any::TypeId, Box<dyn WorldCache>>>,
    pub(in crate::world) painter_overrides: crate::NodeMap<crate::NodePainter>,
    pub(in crate::world) media_time_mappings: crate::NodeMap<crate::MediaTimeMapping>,
    pub(in crate::world) theme: Arc<nana_ui_core::CompiledTheme>,
    pub(in crate::world) installed_theme: Arc<nana_ui_core::CompiledTheme>,
    pub(in crate::world) high_contrast: bool,
    pub(in crate::world) style_model: StyleModelRef,
    pub(in crate::world) theme_state: theme_scope::ThemeRuntimeState,
    pub(in crate::world) generation: u64,
    pub(in crate::world) layout_generation: u64,
    pub(in crate::world) layout_source_epoch: u64,
    pub(in crate::world) framework_strings: Arc<nana_ui_core::FrameworkStrings>,
    #[cfg(any(test, feature = "test-support"))]
    pub(in crate::world) layout_publish_seq: u64,
    pub(in crate::world) layout_moved_roots: Vec<(StableNodeId, bool)>,
    pub(in crate::world) layout_written: NodeSet,
    pub(in crate::world) origin_only_layout: NodeSet,
    pub(in crate::world) origin_only_hit: NodeSet,
    pub(in crate::world) origin_only_blocked: NodeSet,
    pub(in crate::world) pending_origin_runs:
        HashMap<DocumentId, Vec<nana_ui_scene_ir::ExtractedMoveRun>, BuildIdHasher>,
    pub(in crate::world) pending_origin_run_retirements: Vec<(DocumentId, u64)>,
    /// Whether a frame owner consumes origin runs through
    /// [`UiWorld::take_scene_origin_runs`]. Hosts using the original
    /// extraction API keep this off so no per-frame queue accumulates.
    pub(in crate::world) scene_origin_runs: bool,
    pub(in crate::world) accessibility_cache: RefCell<crate::NodeMap<crate::AccessibilityNode>>,
    pub(in crate::world) pending_document_layouts: Vec<(StableNodeId, LayoutBox)>,
    pub(in crate::world) layout_reframe_roots: Vec<StableNodeId>,
    pub(in crate::world) render_epoch: Cell<u32>,
    pub(in crate::world) geometry_frame: Cell<Option<StableNodeId>>,
    pub(in crate::world) geometry_read_page: Cell<bool>,
    pub(in crate::world) page_origins: RefCell<page_origins::PageOrigins>,
    pub(in crate::world) pass_publishes_written_boxes: bool,
    pub(in crate::world) layout_anchor_roots: HashSet<StableNodeId>,
    pub(in crate::world) cursor_style_dirty: bool,
    pub(in crate::world) style_hit_changed: bool,
    pub(in crate::world) counters: WorldCounters,
    pub(in crate::world) frame_extracted_nodes: usize,
    pub(in crate::world) frame_extracted_spans: usize,
    pub(in crate::world) accumulating_frame: bool,
    pub(in crate::world) pending_hot_allocations: Cell<usize>,
    pub(in crate::world) pending_hot_allocated_bytes: Cell<usize>,
    pub(in crate::world) layout_seeds_created: u64,
    pub(in crate::world) validation_nodes_scanned: usize,
    pub(in crate::world) intent_nodes: HashSet<StableNodeId, BuildIdHasher>,
    pub(in crate::world) pending_theme_reads: Cell<usize>,
    pub(in crate::world) pending_layout_copies: Cell<usize>,
    pub(in crate::world) layouts: style::LayoutInterner,
    pub(in crate::world) node_styles: style::NodeStyleInterner,
    pub(in crate::world) inherited_styles: style::InheritedStyleInterner,
    pub(in crate::world) computed_styles: style::ComputedStyleInterner,
    pub(in crate::world) layout_pairs: style_pairs::LayoutPairMemo,
    /// Live node counts indexed by `VisualRole` bit index.
    pub(in crate::world) visual_role_counts: [usize; 32],
    pub(in crate::world) clip_visuals: usize,
    pub(in crate::world) z_index_nodes: usize,
    pub(in crate::world) inert_nodes: usize,
    pub(in crate::world) viewport_basis_nodes: usize,
    pub(in crate::world) viewport_basis: HashMap<DocumentId, HashSet<StableNodeId>, BuildIdHasher>,
    pub(in crate::world) document_viewports:
        HashMap<DocumentId, crate::LayoutViewport, BuildIdHasher>,
    /// Live `@media` evaluation environment mirrored from viewport, theme,
    /// scale factor, and accessibility flags.
    pub(in crate::world) media_env: nana_ui_core::MediaEnv,
    /// All deduplicated `@font-face` rules registered on this world, in
    /// registration order.
    pub(in crate::world) registered_font_faces: Vec<nana_ui_core::FontFaceRule>,
    /// Membership set for O(1) `@font-face` deduplication.
    pub(in crate::world) registered_font_face_set: HashSet<nana_ui_core::FontFaceRule>,
    /// Newly registered `@font-face` rules waiting for host ingestion.
    pub(in crate::world) pending_font_faces: Vec<nana_ui_core::FontFaceRule>,
    /// Reusable membership for the nodes one writeback batch writes. It
    /// rejects duplicate members and run/placement overlaps in O(1) per node
    /// while the paged table keeps sparse or high ids proportional to their
    /// count; each batch clears it instead of retaining retired ids forever.
    pub(in crate::world) writeback_batch: crate::store::DenseNodeMap<()>,
}

impl Default for WorldInvalidation {
    fn default() -> Self {
        let theme = nana_ui_core::builtin_theme_arc(ThemeAppearance::default());
        let media_env = nana_ui_core::MediaEnv {
            color_scheme: if theme.style_model().is_dark_appearance() {
                nana_ui_core::MediaColorScheme::Dark
            } else {
                nana_ui_core::MediaColorScheme::Light
            },
            ..nana_ui_core::MediaEnv::default()
        };
        Self {
            dirty_entities: HashSet::default(),
            pending_layout_invalidations: NodeMap::default(),
            pending_work_revision: 0,
            pending_render_removals: Vec::new(),
            pending_accessibility_removals: Vec::new(),
            paint_recordings: RefCell::new(crate::NodeMap::default()),
            anchor_memo: RefCell::new(None),
            widget_paint_recordings: RefCell::new(crate::NodeMap::default()),
            caches: RefCell::new(HashMap::default()),
            painter_overrides: crate::NodeMap::default(),
            media_time_mappings: crate::NodeMap::default(),
            theme: Arc::clone(&theme),
            installed_theme: theme,
            high_contrast: false,
            style_model: StyleModelRef::default(),
            theme_state: theme_scope::ThemeRuntimeState::default(),
            generation: 0,
            layout_generation: 0,
            layout_source_epoch: 1,
            framework_strings: Arc::default(),
            #[cfg(any(test, feature = "test-support"))]
            layout_publish_seq: 0,
            layout_moved_roots: Vec::new(),
            layout_written: NodeSet::default(),
            origin_only_layout: NodeSet::default(),
            origin_only_hit: NodeSet::default(),
            origin_only_blocked: NodeSet::default(),
            pending_origin_runs: HashMap::default(),
            pending_origin_run_retirements: Vec::new(),
            scene_origin_runs: false,
            accessibility_cache: RefCell::new(crate::NodeMap::default()),
            pending_document_layouts: Vec::new(),
            layout_reframe_roots: Vec::new(),
            render_epoch: Cell::new(0),
            geometry_frame: Cell::new(None),
            geometry_read_page: Cell::new(false),
            page_origins: RefCell::default(),
            pass_publishes_written_boxes: false,
            layout_anchor_roots: HashSet::new(),
            cursor_style_dirty: false,
            style_hit_changed: false,
            counters: WorldCounters::default(),
            frame_extracted_nodes: 0,
            frame_extracted_spans: 0,
            accumulating_frame: false,
            pending_hot_allocations: Cell::new(0),
            pending_hot_allocated_bytes: Cell::new(0),
            layout_seeds_created: 0,
            validation_nodes_scanned: 0,
            intent_nodes: HashSet::default(),
            pending_theme_reads: Cell::new(0),
            pending_layout_copies: Cell::new(0),
            layouts: style::LayoutInterner::default(),
            node_styles: style::NodeStyleInterner::default(),
            inherited_styles: style::InheritedStyleInterner::default(),
            computed_styles: style::ComputedStyleInterner::default(),
            layout_pairs: style_pairs::LayoutPairMemo::default(),
            visual_role_counts: [0; 32],
            clip_visuals: 0,
            z_index_nodes: 0,
            inert_nodes: 0,
            viewport_basis_nodes: 0,
            viewport_basis: HashMap::default(),
            document_viewports: HashMap::default(),
            media_env,
            registered_font_faces: Vec::new(),
            registered_font_face_set: HashSet::new(),
            pending_font_faces: Vec::new(),
            writeback_batch: crate::store::DenseNodeMap::default(),
        }
    }
}

/// Active timelines, presentation overlays, surface presence, and motion state.
pub(in crate::world) struct WorldMotion {
    pub(in crate::world) animations: HashMap<AnimationId, ActiveAnimation>,
    pub(in crate::world) settled_length_overlays: NodeMap<motion::PresentationLengthOverlay>,
    pub(in crate::world) animation_now: Duration,
    pub(in crate::world) presentation_clock: crate::presentation_clock::PresentationClock,
    pub(in crate::world) presentation: nana_ui_core::motion::PresentationStore,
    /// Ends with percentages of runs on `transform`, whose installed tracks
    /// carry them in pixels.
    pub(in crate::world) sized_runs: HashMap<AnimationId, animation::SizedRun>,
    pub(in crate::world) presentation_query_samples: Cell<usize>,
    pub(in crate::world) presentation_samples_at_advance: Cell<usize>,
    pub(in crate::world) last_motion_frame: MotionWorkCounters,
    pub(in crate::world) compositor_layer_requests: HashSet<StableNodeId, BuildIdHasher>,
    pub(in crate::world) motion_descriptors: nana_ui_core::motion::MotionDescriptorStore,
    pub(in crate::world) pending_animation_events: Vec<crate::AnimationEvent>,
    pub(in crate::world) surface_presence: NodeMap<motion::SurfacePresence>,
    pub(in crate::world) closing_surfaces_count: usize,
    /// Despawn-safe auxiliary motion attachments keyed by attachment type.
    pub(in crate::world) attachments: HashMap<std::any::TypeId, Box<dyn MotionAttachment>>,
    pub(in crate::world) reduced_motion: bool,
    pub(in crate::world) eyedropper_supported: bool,
    pub(in crate::world) hover_transitions:
        HashMap<StableNodeId, style::HoverTransition, BuildIdHasher>,
    pub(in crate::world) animation_deadlines: BTreeSet<(Duration, AnimationId)>,
    pub(in crate::world) presentation_transform_documents_cache:
        RefCell<Option<(u64, u64, HashSet<DocumentId>)>>,
    pub(in crate::world) shared_element_nodes: HashMap<
        StableNodeId,
        (
            nana_ui_core::SharedElementKey,
            nana_ui_core::SharedElementTransition,
        ),
        BuildIdHasher,
    >,
    pub(in crate::world) shared_element_snapshots:
        HashMap<(DocumentId, nana_ui_core::SharedElementKey), nana_ui_core::SharedElementSnapshot>,
    pub(in crate::world) pending_shared_element_claims: Vec<(
        StableNodeId,
        nana_ui_core::SharedElementKey,
        nana_ui_core::SharedElementTransition,
        Duration,
    )>,
    #[allow(clippy::type_complexity)]
    pub(in crate::world) shared_element_callbacks:
        HashMap<AnimationId, Vec<Box<dyn FnOnce(StableNodeId, crate::AnimationEventKind) + Send>>>,
}

impl Default for WorldMotion {
    fn default() -> Self {
        Self {
            animations: HashMap::new(),
            settled_length_overlays: NodeMap::default(),
            animation_now: Duration::ZERO,
            presentation_clock: Default::default(),
            presentation: nana_ui_core::motion::PresentationStore::new(),
            sized_runs: HashMap::new(),
            presentation_query_samples: Cell::new(0),
            presentation_samples_at_advance: Cell::new(0),
            last_motion_frame: MotionWorkCounters::default(),
            compositor_layer_requests: HashSet::default(),
            motion_descriptors: nana_ui_core::motion::MotionDescriptorStore::new(),
            pending_animation_events: Vec::new(),
            surface_presence: NodeMap::default(),
            closing_surfaces_count: 0,
            attachments: HashMap::default(),
            reduced_motion: false,
            eyedropper_supported: false,
            hover_transitions: HashMap::default(),
            animation_deadlines: BTreeSet::new(),
            presentation_transform_documents_cache: RefCell::new(None),
            shared_element_nodes: HashMap::default(),
            shared_element_snapshots: HashMap::new(),
            pending_shared_element_claims: Vec::new(),
            shared_element_callbacks: HashMap::new(),
        }
    }
}

pub(crate) trait WorldCache: Send {
    fn clear(&mut self);
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any;
}

impl<T: Send + 'static> WorldCache for Vec<T> {
    fn clear(&mut self) {
        Vec::clear(self);
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

pub(in crate::world) trait MotionAttachment: Send {
    fn forget_node(&mut self, id: StableNodeId);
    fn is_empty(&self) -> bool;
    fn as_any(&self) -> &dyn std::any::Any;
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any;
}

/// Text presenters, language/scale defaults, and editor caches.
pub(in crate::world) struct WorldText {
    pub(in crate::world) hidden_carets: Vec<StableNodeId>,
    pub(in crate::world) presenters: HashMap<String, Box<dyn TextPresenter>>,
    pub(in crate::world) text_backend: Option<crate::text_node::TextBackendEpoch>,
    pub(in crate::world) default_language: Option<nana_text::font::LanguageTag>,
    pub(in crate::world) engine_fallback_language: Option<nana_text::font::LanguageTag>,
    pub(in crate::world) default_text_scale: f32,
    pub(in crate::world) document_text_scales: HashMap<DocumentId, f32, BuildIdHasher>,
    pub(in crate::world) text_backend_changed: bool,
    pub(in crate::world) text_input_adaptive_updates: Vec<StableNodeId>,
    pub(in crate::world) text_work: nana_text::TextWorkCounters,
    pub(in crate::world) text_frame_work: nana_text::TextWorkCounters,
    pub(in crate::world) pending_edit_work: nana_text::TextWorkCounters,
    pub(in crate::world) text_shown: Vec<StableNodeId>,
    pub(in crate::world) strut_candidates: Vec<StableNodeId>,
    pub(in crate::world) document_text_selections:
        HashMap<DocumentId, crate::DocumentTextSelection, BuildIdHasher>,
    pub(in crate::world) editor_caches: EditorPresentationCaches,
}

impl Default for WorldText {
    fn default() -> Self {
        Self {
            hidden_carets: Vec::new(),
            presenters: HashMap::new(),
            text_backend: None,
            default_language: None,
            engine_fallback_language: None,
            default_text_scale: 1.0,
            document_text_scales: HashMap::default(),
            text_backend_changed: false,
            text_input_adaptive_updates: Vec::new(),
            text_work: nana_text::TextWorkCounters::default(),
            text_frame_work: nana_text::TextWorkCounters::default(),
            pending_edit_work: nana_text::TextWorkCounters::default(),
            text_shown: Vec::new(),
            strut_candidates: Vec::new(),
            document_text_selections: HashMap::default(),
            editor_caches: EditorPresentationCaches::default(),
        }
    }
}

/// Per-document hit index and query scratch buffers.
#[derive(Default)]
pub(in crate::world) struct WorldHitIndex {
    pub(in crate::world) hit_test_index: HashMap<DocumentId, HitIndex, BuildIdHasher>,
    /// Documents laid out outside a frame, whose index the first question
    /// about a point builds ([`UiWorld::hit_index_of`]). A document is in
    /// this or in `hit_test_index`, never in both: only the latter is patched.
    pub(in crate::world) on_demand: HashMap<DocumentId, OnceCell<HitIndex>, BuildIdHasher>,
    pub(in crate::world) non_scroll_hit_dirty: HashSet<StableNodeId, BuildIdHasher>,
    pub(in crate::world) pointer_events_memo: RefCell<Option<NodeMap<PointerEventsSpec>>>,
    pub(in crate::world) hit_test_queries: Cell<u64>,
    pub(in crate::world) hit_scratch: RefCell<hit_test::HitScratch>,
    /// Explicit per-node window hit-test override (`MutationQueue::set_hit_test_behavior`).
    pub(in crate::world) hit_behaviors: crate::NodeMap<nana_ui_core::HitTestBehavior>,
    /// Monotonic counter bumped whenever hit-test geometry, clips, visibility,
    /// or native interaction intent changes. Zero bumps on static frames or pointer moves.
    pub(in crate::world) region_epoch: u64,
}

/// Scroll containers, content-bounds index, deferred clamps, and frame deltas.
#[derive(Default)]
pub(in crate::world) struct WorldScroll {
    pub(in crate::world) hit_updates: Vec<(StableNodeId, [f32; 2])>,
    pub(in crate::world) content_bounds: RefCell<scroll_bounds::ContentBoundsIndex>,
    pub(in crate::world) containers: NodeSet,
    pub(in crate::world) restyled: Vec<StableNodeId>,
    pub(in crate::world) layout_touched: bool,
    pub(in crate::world) requested: Vec<(StableNodeId, ScrollOffset)>,
    pub(in crate::world) reclamped: HashSet<StableNodeId, BuildIdHasher>,
    pub(in crate::world) resized: HashSet<StableNodeId, BuildIdHasher>,
    pub(in crate::world) lanes: super::settled_width::ScrollbarLanes,
}

/// Overlays, sticky/responsive/i18n/replaced indexes, drop targets, and a11y.
#[derive(Default)]
pub(in crate::world) struct WorldOverlaysA11y {
    pub(in crate::world) sticky_nodes: crate::StickyDependencies,
    pub(in crate::world) triggered_overlays: HashSet<StableNodeId, BuildIdHasher>,
    pub(in crate::world) select_menus: HashSet<StableNodeId, BuildIdHasher>,
    pub(in crate::world) overlay_host_nodes: HashSet<StableNodeId, BuildIdHasher>,
    pub(in crate::world) overlay_hosts_by_document:
        HashMap<DocumentId, HashSet<StableNodeId>, BuildIdHasher>,
    pub(in crate::world) overlay_dependents:
        HashMap<StableNodeId, HashSet<StableNodeId>, BuildIdHasher>,
    pub(in crate::world) labelled_by: HashMap<StableNodeId, StableNodeId, BuildIdHasher>,
    pub(in crate::world) labels: HashMap<StableNodeId, HashSet<StableNodeId>, BuildIdHasher>,
    pub(in crate::world) live_regions: HashMap<StableNodeId, AccessibilityLive, BuildIdHasher>,
    pub(in crate::world) selected: HashMap<StableNodeId, bool, BuildIdHasher>,
    pub(in crate::world) disabled_reasons: HashMap<StableNodeId, Arc<str>, BuildIdHasher>,
    pub(in crate::world) replaced: replaced::ReplacedIndex,
    pub(in crate::world) responsive: responsive::ResponsiveIndex,
    pub(in crate::world) i18n: i18n::I18nIndex,
    pub(in crate::world) drop_targets:
        HashMap<StableNodeId, nana_ui_core::DropAccepts, BuildIdHasher>,
    pub(in crate::world) drop_hover: Option<(StableNodeId, nana_ui_core::DropEffect)>,
    #[cfg(any(test, feature = "layout-verify"))]
    pub(in crate::world) accessibility_shipped: accessibility::ShippedAccessibility,
}
