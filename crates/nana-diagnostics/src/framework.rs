//! NanaUI's own events and metrics (domains `0x0001..=0x0009`). IDs are part
//! of the `.nlog` contract: never renumber, only append.
//!
//! Framework crates record these; applications define their own descriptors
//! in domains from [`Domain::APPLICATION_MIN`].

use crate::metric::{HistogramCells, Metric};
use crate::schema::{Domain, EventDescriptor, FieldDescriptor as F, Severity};

macro_rules! histogram {
    ($(#[$meta:meta])* $vis:vis $name:ident, $domain:expr, $id:expr, $label:expr, $unit:expr) => {
        $(#[$meta])*
        $vis static $name: Metric = Metric::histogram($domain, $id, $label, $unit, {
            static CELLS: HistogramCells = HistogramCells::new();
            &CELLS
        });
    };
}

pub mod runtime {
    use super::*;
    const D: Domain = Domain::RUNTIME;

    histogram!(
        /// CPU time of each profiled flush that ran at least one stage.
        pub FRAME_CPU_NS, D, 1, "runtime.flush.cpu", "ns");
    /// Profiled flushes that ran at least one stage (failed ones included).
    pub static FLUSHES: Metric = Metric::counter(D, 2, "runtime.flushes", "count");
    histogram!(pub FLUSH_PASSES, D, 3, "runtime.flush.passes", "count");
    /// Flushes that hit the pass limit. The host reports the failure itself
    /// (rate-limited); this counts every occurrence.
    pub static FLUSH_DID_NOT_SETTLE: Metric =
        Metric::counter(D, 4, "runtime.flush.did_not_settle", "count");
    /// Flushes that failed in style resolution or text / layout.
    pub static FLUSH_FAILED: Metric = Metric::counter(D, 5, "runtime.flush.failed", "count");

    histogram!(pub STAGE_INPUT_NS, D, 10, "runtime.stage.input", "ns");
    histogram!(pub STAGE_RECONCILE_NS, D, 11, "runtime.stage.reconcile", "ns");
    histogram!(pub STAGE_STYLE_NS, D, 12, "runtime.stage.style", "ns");
    histogram!(pub STAGE_TEXT_SHAPE_NS, D, 13, "runtime.stage.text_shape", "ns");
    histogram!(pub STAGE_LAYOUT_NS, D, 14, "runtime.stage.layout", "ns");
    histogram!(pub STAGE_HIT_TEST_NS, D, 15, "runtime.stage.hit_test", "ns");
    histogram!(pub STAGE_ACCESSIBILITY_NS, D, 16, "runtime.stage.accessibility", "ns");
    histogram!(pub STAGE_ANIMATION_NS, D, 17, "runtime.stage.animation", "ns");
    histogram!(pub STAGE_EXTRACT_NS, D, 18, "runtime.stage.extract", "ns");

    // Canonical input and presentation mapping counters. IDs are append-only;
    // source/device detail remains in the endpoint/router snapshots so the
    // high-frequency path does not allocate diagnostic events.
    pub static INPUT_EVENTS: Metric = Metric::counter(D, 20, "runtime.input.events", "count");
    pub static INPUT_COALESCED: Metric = Metric::counter(D, 21, "runtime.input.coalesced", "count");
    pub static INPUT_PAYLOAD_BYTES: Metric =
        Metric::counter(D, 23, "runtime.input.payload_bytes", "bytes");
    pub static INPUT_ROUTE_REJECTED: Metric =
        Metric::counter(D, 24, "runtime.input.route_rejected", "count");
    pub static INPUT_CLIP_REJECTIONS: Metric =
        Metric::counter(D, 26, "runtime.input.clip_rejections", "count");
    histogram!(pub INPUT_ROUTE_NS, D, 31, "runtime.input.route", "ns");
    /// Hit-test queries input routing made (one per uncaptured pointer
    /// event at most), read from the world's own count.
    pub static INPUT_HIT_TESTS: Metric = Metric::counter(D, 33, "runtime.input.hit_tests", "count");
    pub static INPUT_ROUTED_DISPATCHES: Metric =
        Metric::counter(D, 34, "runtime.input.routed_dispatches", "count");
    pub static INPUT_FOCUS_CHANGES: Metric =
        Metric::counter(D, 35, "runtime.input.focus_changes", "count");
    pub static INPUT_CAPTURE_CHANGES: Metric =
        Metric::counter(D, 36, "runtime.input.capture_changes", "count");
    pub static INPUT_HOVER_CHANGES: Metric =
        Metric::counter(D, 37, "runtime.input.hover_changes", "count");
    // Retired with the host-request queue, the coordinate bridge, a routing
    // cache that never existed and the endpoint's own validation (the router
    // counts rejections in 24); the IDs stay taken:
    // 22 runtime.input.stale_dropped, 25 runtime.input.inverse_recomputes, 27 runtime.host_requests.enqueued,
    // 28 runtime.host_requests.rejected, 29 runtime.host_requests.drained,
    // 30 runtime.host_requests.stale, 32 runtime.input.mapping,
    // 38 runtime.input.routing_cache_hits, 39 runtime.input.routing_cache_misses.
    // 47–49 reserved.

    /// Reactive view flushes that ran at least one effect.
    pub static REACTIVE_FLUSHES: Metric =
        Metric::counter(D, 40, "runtime.reactive.flushes", "count");
    /// Signal writes (`set` / `update`), whether or not anything subscribed.
    pub static REACTIVE_SIGNAL_WRITES: Metric =
        Metric::counter(D, 41, "runtime.reactive.signal_writes", "count");
    /// Effects a flush ran: node bindings, structural blocks and watchers.
    pub static REACTIVE_EFFECTS_RUN: Metric =
        Metric::counter(D, 42, "runtime.reactive.effects_run", "count");
    /// Nodes whose bound fields actually changed and were projected.
    pub static REACTIVE_NODES_PATCHED: Metric =
        Metric::counter(D, 43, "runtime.reactive.nodes_patched", "count");
    /// Mutation commits the binding batches made (one per flush round).
    pub static REACTIVE_COMMITS: Metric =
        Metric::counter(D, 44, "runtime.reactive.commits", "count");
    histogram!(pub REACTIVE_FLUSH_NS, D, 45, "runtime.reactive.flush", "ns");
    /// Painted nodes emitted with a `url()` `mask-image`, which their
    /// painter's output does not take: it draws unmasked.
    pub static PAINT_MASK_UNSUPPORTED: Metric =
        Metric::counter(D, 46, "runtime.paint.mask_unsupported", "count");
    /// Style nodes resolved during style pass.
    pub static STYLE_NODES_RESOLVED: Metric =
        Metric::counter(D, 50, "runtime.style.nodes_resolved", "count");
    /// Hit-test entries rebuilt or updated.
    pub static HIT_TEST_NODES_REBUILT: Metric =
        Metric::counter(D, 51, "runtime.hit_test.nodes_rebuilt", "count");
    /// Scene nodes extracted in frame delta.
    pub static SCENE_NODES_EXTRACTED: Metric =
        Metric::counter(D, 52, "runtime.extract.nodes_extracted", "count");
    /// Scene nodes whose extracted state changed.
    pub static SCENE_NODES_CHANGED: Metric =
        Metric::counter(D, 53, "runtime.extract.nodes_changed", "count");
    /// Nodes skipped by theme dependency mask on theme/scope install (#106).
    pub static THEME_DEPENDENCY_SKIPPED: Metric =
        Metric::counter(D, 54, "runtime.theme.dependency_skipped", "count");
    /// Candidate nodes whose `ResolvedStyle` stayed identical (#106).
    pub static RESOLVED_STYLE_UNCHANGED: Metric =
        Metric::counter(D, 55, "runtime.style.resolved_unchanged", "count");
    /// Nodes touched only by a `MOTION_POLICY` theme delta (#106).
    pub static THEME_MOTION_POLICY_INVALIDATIONS: Metric =
        Metric::counter(D, 56, "runtime.theme.motion_policy_invalidations", "count");
    /// `ThemeScope` cache hits (#104).
    pub static THEME_SCOPE_CACHE_HITS: Metric =
        Metric::counter(D, 57, "runtime.theme.scope_cache_hits", "count");
    /// `ThemeScope` cache misses (#104).
    pub static THEME_SCOPE_CACHE_MISSES: Metric =
        Metric::counter(D, 58, "runtime.theme.scope_cache_misses", "count");
    /// Modal focus trap activations (#111).
    pub static FOCUS_TRAP_ENTERS: Metric =
        Metric::counter(D, 59, "runtime.focus.trap_enters", "count");
    /// Modal focus trap exits (#111).
    pub static FOCUS_TRAP_EXITS: Metric =
        Metric::counter(D, 60, "runtime.focus.trap_exits", "count");
    /// Currently active modal focus traps (#111).
    pub static FOCUS_TRAPS_ACTIVE: Metric =
        Metric::gauge(D, 61, "runtime.focus.traps_active", "count");
    /// Directional or explicit-neighbor focus navigation queries (#111).
    pub static FOCUS_NAVIGATION_QUERIES: Metric =
        Metric::counter(D, 62, "runtime.focus.navigation_queries", "count");
    /// Candidate nodes evaluated during focus navigation queries (#111).
    pub static FOCUS_NAVIGATION_CANDIDATES: Metric =
        Metric::counter(D, 63, "runtime.focus.navigation_candidates", "count");
    /// Fault: a `ThemeScope` patch failed fail-closed validation and kept the parent theme.
    pub static THEME_SCOPE_INVALID_PATCH: EventDescriptor = EventDescriptor::new(
        D,
        7,
        "runtime.theme.scope_invalid_patch",
        Severity::Warn,
        &[F::u64("node")],
    );

    /// Fault: effects kept re-queueing each other past the round limit; the
    /// rest of the queue was dropped.
    pub static REACTIVE_DID_NOT_SETTLE: EventDescriptor = EventDescriptor::new(
        D,
        1,
        "runtime.reactive.did_not_settle",
        Severity::Error,
        &[F::u64("rounds")],
    );
    /// Fault: a signal was read or written after its scope was disposed. The
    /// message names where it was created.
    pub static REACTIVE_DISPOSED_ACCESS: EventDescriptor = EventDescriptor::new(
        D,
        2,
        "runtime.reactive.disposed_access",
        Severity::Error,
        &[],
    );
    /// Fault (debug builds): a binding the `.vue` compiler declared static
    /// read a signal outside its declared dependencies. The message names
    /// the template site.
    pub static REACTIVE_STATIC_DEPS_MISMATCH: EventDescriptor = EventDescriptor::new(
        D,
        3,
        "runtime.reactive.static_deps_mismatch",
        Severity::Error,
        &[],
    );
    /// Fault: a view failed (`Err`) with no error boundary above it to show
    /// it. The message carries the error.
    pub static VIEW_ERROR_UNHANDLED: EventDescriptor =
        EventDescriptor::new(D, 4, "runtime.view.error_unhandled", Severity::Error, &[]);
    /// A compiled `@container` rule set an element cannot follow: the
    /// container rules its classes apply ask more than one container or
    /// axis, or use more than 16 breakpoints. None of them apply to it; the
    /// message names where the element's classes were given.
    pub static VIEW_CONTAINER_QUERY_UNSUPPORTED: EventDescriptor = EventDescriptor::new(
        D,
        5,
        "runtime.view.container_query_unsupported",
        Severity::Warn,
        &[F::u64("breakpoints")],
    );
    /// An element was given more conditional classes than one can have; the
    /// one that came last never applies. The message names where it was given.
    pub static VIEW_CONDITIONAL_CLASS_DROPPED: EventDescriptor = EventDescriptor::new(
        D,
        9,
        "runtime.view.conditional_class_dropped",
        Severity::Error,
        &[F::u64("limit")],
    );
    /// A snippet regex transform was invoked without the `snippet-transforms`
    /// feature enabled; placeholder value passed through unchanged.
    pub static SNIPPET_TRANSFORM_UNAVAILABLE: EventDescriptor = EventDescriptor::new(
        D,
        6,
        "runtime.snippet.transform_unavailable",
        Severity::Warn,
        &[],
    );
    /// A node's non-identity `filter` sits below `depth` filtering groups on
    /// its ancestor chain, the most one chain composites
    /// (`ColorFilter::MAX_CHAIN_DEPTH`): it draws unfiltered, its subtree
    /// still drawn. Reported once per node.
    pub static PAINT_FILTER_DEPTH_EXCEEDED: EventDescriptor = EventDescriptor::new(
        D,
        8,
        "runtime.paint.filter_depth_exceeded",
        Severity::Warn,
        &[F::u64("node"), F::u64("depth")],
    );
    /// Content of a drag was over the transfer's limit (`max_bytes`): the drop
    /// goes on without that format.
    pub static DRAG_CONTENT_TOO_LARGE: EventDescriptor = EventDescriptor::new(
        D,
        10,
        "runtime.input.drag_content_too_large",
        Severity::Warn,
        &[F::u64("bytes"), F::u64("max_bytes")],
    );
}

pub mod layout {
    use super::*;
    const D: Domain = Domain::LAYOUT;

    histogram!(pub PASS_NS, D, 1, "layout.pass", "ns");
    pub static INVOCATIONS: Metric = Metric::counter(D, 2, "layout.invocations", "count");
    pub static FULL_INVOCATIONS: Metric = Metric::counter(D, 3, "layout.full_invocations", "count");
    histogram!(pub DIRTY_ROOTS, D, 4, "layout.dirty_roots", "count");
    histogram!(
        /// Boxes the layout engine emitted for the pass.
        pub BOXES_LAID_OUT, D, 5, "layout.boxes_laid_out", "count");
    histogram!(
        /// Dynamic Layout line solves a pass ran, cold or re-shared.
        pub DYNAMIC_SOLVES, D, 6, "layout.dynamic.solves", "count");
    histogram!(
        /// Elasticity envelopes a pass built over a kept one whose inputs moved.
        pub DYNAMIC_ENVELOPE_REBUILDS, D, 7, "layout.dynamic.envelope_rebuilds", "count");
    histogram!(
        /// Line solves that hit a budget and shared a class by capacity.
        pub DYNAMIC_BUDGET_FALLBACKS, D, 8, "layout.dynamic.budget_fallbacks", "count");
    /// Nodes measured during layout passes.
    pub static MEASURE_NODES: Metric = Metric::counter(D, 9, "layout.measure_nodes", "count");
    /// Nodes placed during layout passes.
    pub static PLACEMENT_NODES: Metric = Metric::counter(D, 10, "layout.placement_nodes", "count");
}

pub mod text {
    use super::*;
    const D: Domain = Domain::TEXT;

    pub static SHAPE_HITS: Metric = Metric::counter(D, 1, "text.shape.hits", "count");
    pub static SHAPE_MISSES: Metric = Metric::counter(D, 2, "text.shape.misses", "count");
    pub static LAYOUT_HITS: Metric = Metric::counter(D, 3, "text.layout.hits", "count");
    pub static LAYOUT_MISSES: Metric = Metric::counter(D, 4, "text.layout.misses", "count");
    pub static GLYPHS_RESOLVED: Metric = Metric::counter(D, 5, "text.glyphs_resolved", "count");
    pub static ATLAS_EVICTIONS: Metric = Metric::counter(D, 6, "text.atlas.evictions", "count");
    /// Page requests the byte budget refused (the event is throttled).
    pub static ATLAS_BUDGET_REFUSALS: Metric =
        Metric::counter(D, 7, "text.atlas.budget_refusals", "count");
    /// Frames that left paragraphs undrawn because a target's glyphs did not
    /// fit the device's storage binding (the event is throttled).
    pub static INSTANCE_LIMIT_FRAMES: Metric =
        Metric::counter(D, 8, "text.instances.limit_frames", "count");

    pub static ATLAS_PAGE_OPENED: EventDescriptor = EventDescriptor::new(
        D,
        1,
        "text.atlas.page_opened",
        Severity::Debug,
        &[F::u64("edge"), F::u64("bytes"), F::u64("atlas_bytes")],
    );
    pub static ATLAS_BUDGET_EXHAUSTED: EventDescriptor = EventDescriptor::new(
        D,
        2,
        "text.atlas.budget_exhausted",
        Severity::Warn,
        &[F::u64("bytes"), F::u64("budget")],
    );
    pub static ATLAS_COMPACTED: EventDescriptor = EventDescriptor::new(
        D,
        3,
        "text.atlas.compacted",
        Severity::Debug,
        &[F::u64("pages")],
    );
    /// `slots` the frame's paragraphs asked for, `limit` the device allows,
    /// `skipped` the paragraphs left undrawn — the largest first.
    pub static INSTANCE_LIMIT_EXCEEDED: EventDescriptor = EventDescriptor::new(
        D,
        4,
        "text.instances.limit_exceeded",
        Severity::Warn,
        &[F::u64("slots"), F::u64("limit"), F::u64("skipped")],
    );
    /// A localized message no locale in its chain has: once per locale
    /// asked and message, as the lookup cache is filled.
    pub static I18N_MESSAGE_MISSING: EventDescriptor =
        EventDescriptor::new(D, 5, "text.i18n.message_missing", Severity::Warn, &[]);
    /// Fault: a catalog pattern that is not a message; it is shown as
    /// written. `at` is the byte the parse stopped at.
    pub static I18N_PATTERN_INVALID: EventDescriptor = EventDescriptor::new(
        D,
        6,
        "text.i18n.pattern_invalid",
        Severity::Error,
        &[F::u64("at")],
    );
    /// A message argument a localized `node` does not give, or gives as the
    /// wrong kind; the output names it.
    pub static I18N_ARGUMENT_INVALID: EventDescriptor = EventDescriptor::new(
        D,
        7,
        "text.i18n.argument_invalid",
        Severity::Warn,
        &[F::u64("node")],
    );
}

pub mod gpu {
    use super::*;
    const D: Domain = Domain::GPU;

    pub static UPLOAD_BYTES: Metric = Metric::counter(D, 1, "gpu.upload_bytes", "bytes");
    histogram!(pub DRAW_CALLS, D, 2, "gpu.draw_calls", "count");
    pub static FRAMES_PRESENTED: Metric = Metric::counter(D, 3, "gpu.frames_presented", "count");
    pub static FRAMES_SKIPPED: Metric = Metric::counter(D, 4, "gpu.frames_skipped", "count");
    histogram!(
        /// `queue.submit` wall time.
        pub SUBMIT_NS, D, 5, "gpu.submit", "ns");
    pub static BUFFER_REALLOCATIONS: Metric =
        Metric::counter(D, 6, "gpu.buffer_reallocations", "count");
    pub static SURFACE_OUTDATED: Metric = Metric::counter(D, 7, "gpu.surface.outdated", "count");
    pub static SURFACE_LOST: Metric = Metric::counter(D, 8, "gpu.surface.lost", "count");
    pub static SURFACE_TIMEOUT: Metric = Metric::counter(D, 9, "gpu.surface.timeout", "count");
    histogram!(
        /// Submit → the host observing the work complete. An upper bound on
        /// GPU time: completion is noticed at the next redraw's poll, and a
        /// sample is kept only when that poll came within 50 ms of the one
        /// before (after idle time it would measure the idle, not the GPU). Exact GPU time needs
        /// timestamp queries, which Metal cannot write inside an encoder.
        pub COMPLETION_NS, D, 10, "gpu.completion", "ns"
    );
    /// A `FrameContext` dropped without being submitted.
    pub static FRAMES_DISCARDED: Metric = Metric::counter(D, 11, "gpu.frames_discarded", "count");
    pub static TRANSIENT_POOL_HITS: Metric =
        Metric::counter(D, 12, "gpu.transient_pool_hits", "count");
    pub static TRANSIENT_POOL_MISSES: Metric =
        Metric::counter(D, 13, "gpu.transient_pool_misses", "count");
    pub static PIPELINE_REGISTRY_HITS: Metric =
        Metric::counter(D, 14, "gpu.pipeline_registry_hits", "count");
    pub static PIPELINE_REGISTRY_MISSES: Metric =
        Metric::counter(D, 15, "gpu.pipeline_registry_misses", "count");
    pub static FRAME_SLOT_STALLS: Metric = Metric::counter(D, 16, "gpu.frame_slot_stalls", "count");
    pub static RETIRED_RESOURCES: Metric = Metric::counter(D, 17, "gpu.retired_resources", "count");
    /// Retired: the texture realization cache it counted was removed. The
    /// id stays reserved.
    pub static REALIZATION_HITS: Metric = Metric::counter(D, 18, "gpu.realization_hits", "count");
    pub static REALIZATION_MISSES: Metric =
        Metric::counter(D, 19, "gpu.realization_misses", "count");
    /// Writes renderers queued through frame uploads.
    pub static UPLOAD_WRITES: Metric = Metric::counter(D, 20, "gpu.upload_writes", "count");
    /// Copy commands those writes became after merging adjacent ranges.
    pub static UPLOAD_COPIES: Metric = Metric::counter(D, 21, "gpu.upload_copies", "count");
    /// Upload command buffers submitted: at most one per frame submission.
    pub static UPLOAD_FLUSHES: Metric = Metric::counter(D, 22, "gpu.upload_flushes", "count");
    /// Staging chunks the upload ring had to create.
    pub static UPLOAD_RING_ALLOCATIONS: Metric =
        Metric::counter(D, 23, "gpu.upload_ring_allocations", "count");
    /// Flushes that waited for an in-flight chunk because the ring was full.
    pub static UPLOAD_RING_WAITS: Metric = Metric::counter(D, 24, "gpu.upload_ring_waits", "count");
    /// `begin_frame` calls that blocked on the oldest in-flight frame.
    pub static FRAME_SLOT_WAITS: Metric = Metric::counter(D, 25, "gpu.frame_slot_waits", "count");
    /// Submits (or producer frame starts) that waited for their lane's
    /// oldest unfinished submission: the submission budget at work.
    pub static SUBMISSION_BUDGET_WAITS: Metric =
        Metric::counter(D, 67, "gpu.submission_budget_waits", "count");
    // Who holds the shared queue and who waits for it. A blocked `Present` is
    // made under the submission-order lock, so it stalls every other lane.
    histogram!(
        /// A presentation frame waiting for the submission-order lock: another
        /// thread was submitting or presenting.
        pub PRESENTATION_LOCK_WAIT_NS, D, 71, "gpu.submit.presentation.lock_wait", "ns");
    histogram!(
        /// `Queue::submit` alone for a presentation frame, inside the lock.
        pub PRESENTATION_QUEUE_NS, D, 72, "gpu.submit.presentation.queue", "ns");
    histogram!(
        /// A producer frame waiting for the submission-order lock.
        pub PRODUCER_LOCK_WAIT_NS, D, 73, "gpu.submit.producer.lock_wait", "ns");
    histogram!(
        /// `Queue::submit` alone for a producer frame, inside the lock.
        pub PRODUCER_QUEUE_NS, D, 74, "gpu.submit.producer.queue", "ns");
    histogram!(
        /// A window swapchain present waiting for the submission-order lock.
        pub WINDOW_PRESENT_LOCK_WAIT_NS, D, 75, "gpu.present.window.lock_wait", "ns");
    histogram!(
        /// A window swapchain's `Present` alone, inside the lock.
        pub WINDOW_PRESENT_NS, D, 76, "gpu.present.window", "ns");
    histogram!(
        /// A native (composition visual) swapchain present waiting for the
        /// submission-order lock.
        pub NATIVE_PRESENT_LOCK_WAIT_NS, D, 77, "gpu.present.native.lock_wait", "ns");
    histogram!(
        /// A native (composition visual) swapchain's `Present` alone, inside the
        /// lock.
        pub NATIVE_PRESENT_NS, D, 78, "gpu.present.native", "ns");
    /// Native surface frames skipped because the compositor had not yet
    /// released one: the producer went on instead of waiting.
    pub static NATIVE_PRESENT_SKIPPED: Metric =
        Metric::counter(D, 79, "gpu.present.native.skipped", "count");
    /// Frame binding observed a live exchange epoch gap and retained the last
    /// presented frame until its replacement was published.
    pub static FRAME_BINDING_REPLACEMENT_GAPS: Metric =
        Metric::counter(D, 30, "gpu.frame_binding.replacement_gaps", "count");
    /// A frame binding had to show its transparent placeholder.
    pub static FRAME_BINDING_PLACEHOLDER_BINDS: Metric =
        Metric::counter(D, 31, "gpu.frame_binding.placeholder_binds", "count");
    /// A frame binding completed a replacement swap.
    pub static FRAME_BINDING_REPLACEMENTS: Metric =
        Metric::counter(D, 32, "gpu.frame_binding.replacements", "count");
    /// A frame was rejected by the binding's acceptance policy.
    pub static FRAME_BINDING_REJECTIONS: Metric =
        Metric::counter(D, 33, "gpu.frame_binding.rejections", "count");

    // Presentation/output boundary (Issue #242). IDs are append-only; these
    // counters keep fallback and extra work observable without allocating
    // diagnostic strings on the frame path.
    pub static OUTPUT_EXTRA_PASSES: Metric =
        Metric::counter(D, 41, "gpu.output.extra_passes", "count");
    pub static OUTPUT_GPU_COPIES: Metric = Metric::counter(D, 42, "gpu.output.gpu_copies", "count");
    pub static OUTPUT_TARGET_RECREATES: Metric =
        Metric::counter(D, 44, "gpu.output.target_recreates", "count");
    pub static OUTPUT_CONTENT_REVISIONS: Metric =
        Metric::counter(D, 45, "gpu.output.content_revisions", "count");
    pub static OUTPUT_IDLE_REUSE_FRAMES: Metric =
        Metric::counter(D, 46, "gpu.output.idle_reuse_frames", "count");
    pub static OUTPUT_RESOLVES: Metric = Metric::counter(D, 47, "gpu.output.resolves", "count");
    pub static OUTPUT_GPU_COPY_BYTES: Metric =
        Metric::counter(D, 48, "gpu.output.gpu_copy_bytes", "bytes");
    pub static OUTPUT_GPU_CONVERT_PASSES: Metric =
        Metric::counter(D, 49, "gpu.output.gpu_convert_passes", "count");
    // Retired with the render-target planner (no caller planned a topology:
    // window outputs paint the window's scene into their own surface); the IDs
    // stay taken: 40 gpu.output.target_plan_rebuilds, 43 gpu.output.cpu_readbacks,
    // 50 gpu.output.cpu_fallback_frames, 51 gpu.output.canonical_target_count,
    // 52 gpu.output.consumer_count.
    pub static OUTPUT_PLAN_REBUILDS: Metric =
        Metric::counter(D, 53, "gpu.output.plan_rebuilds", "count");
    pub static OUTPUT_UI_RENDERS: Metric = Metric::counter(D, 54, "gpu.output.ui_renders", "count");
    pub static OUTPUT_SUBMISSIONS: Metric =
        Metric::counter(D, 55, "gpu.output.submissions", "count");
    pub static OUTPUT_CPU_READBACKS: Metric =
        Metric::counter(D, 56, "gpu.output.cpu_readbacks", "count");
    pub static OUTPUT_DEFERRED: Metric = Metric::counter(D, 57, "gpu.output.deferred", "count");

    // Explicit, low-frequency consumer snapshots. Frame paths update metrics only.
    pub static OUTPUT_TRACE_ROUTE: EventDescriptor = EventDescriptor::new(
        D,
        21,
        "gpu.output.trace.route",
        Severity::Debug,
        &[
            F::u64("trace"),
            F::u64("producer"),
            F::u64("consumer"),
            F::u64("path"),
        ],
    );
    pub static OUTPUT_TRACE_TARGET: EventDescriptor = EventDescriptor::new(
        D,
        22,
        "gpu.output.trace.target",
        Severity::Debug,
        &[
            F::u64("trace"),
            F::u64("format"),
            F::u64("width"),
            F::u64("height"),
        ],
    );
    pub static OUTPUT_TRACE_VERSION: EventDescriptor = EventDescriptor::new(
        D,
        23,
        "gpu.output.trace.version",
        Severity::Debug,
        &[
            F::u64("trace"),
            F::u64("device"),
            F::u64("resource"),
            F::u64("revision"),
        ],
    );
    pub static OUTPUT_TRACE_WORK: EventDescriptor = EventDescriptor::new(
        D,
        24,
        "gpu.output.trace.work",
        Severity::Debug,
        &[
            F::u64("trace"),
            F::u64("passes"),
            F::u64("copies"),
            F::u64("copy_bytes"),
        ],
    );
    pub static OUTPUT_TRACE_WAIT: EventDescriptor = EventDescriptor::new(
        D,
        25,
        "gpu.output.trace.wait",
        Severity::Debug,
        &[
            F::u64("trace"),
            F::u64("observed"),
            F::u64("waits"),
            F::u64("stalls"),
        ],
    );
    pub static OUTPUT_TRACE_RECREATE: EventDescriptor = EventDescriptor::new(
        D,
        26,
        "gpu.output.trace.recreate",
        Severity::Debug,
        &[
            F::u64("trace"),
            F::u64("count"),
            F::u64("reason"),
            F::u64("role"),
        ],
    );
    pub static OUTPUT_TRACE_TRANSPORT: EventDescriptor = EventDescriptor::new(
        D,
        27,
        "gpu.output.trace.transport",
        Severity::Debug,
        &[
            F::u64("trace"),
            F::u64("submissions"),
            F::u64("readbacks"),
            F::u64("deferred"),
        ],
    );
    pub static OUTPUT_TRACE_PRODUCER: EventDescriptor = EventDescriptor::new(
        D,
        28,
        "gpu.output.trace.producer",
        Severity::Debug,
        &[
            F::u64("trace"),
            F::u64("renders"),
            F::u64("resolves"),
            F::u64("reuses"),
        ],
    );
    pub static OUTPUT_TRACE_STATE: EventDescriptor = EventDescriptor::new(
        D,
        29,
        "gpu.output.trace.state",
        Severity::Debug,
        &[
            F::u64("trace"),
            F::u64("state"),
            F::u64("reason"),
            F::u64("role"),
        ],
    );
    pub static OUTPUT_CONSUMER_PASSES: Metric =
        Metric::counter(D, 58, "gpu.output.consumer.passes", "count");
    pub static OUTPUT_CONSUMER_COPIES: Metric =
        Metric::counter(D, 59, "gpu.output.consumer.copies", "count");
    pub static OUTPUT_CONSUMER_COPY_BYTES: Metric =
        Metric::counter(D, 60, "gpu.output.consumer.copy_bytes", "bytes");
    pub static OUTPUT_CONSUMER_READBACKS: Metric =
        Metric::counter(D, 61, "gpu.output.consumer.readbacks", "count");
    pub static OUTPUT_CONSUMER_DEFERRED: Metric =
        Metric::counter(D, 62, "gpu.output.consumer.deferred", "count");
    pub static OUTPUT_CONSUMER_SUBMISSIONS: Metric =
        Metric::counter(D, 63, "gpu.output.consumer.submissions", "count");
    pub static OUTPUT_CONSUMER_WAITS: Metric =
        Metric::counter(D, 64, "gpu.output.consumer.waits", "count");
    pub static OUTPUT_CONSUMER_STALLS: Metric =
        Metric::counter(D, 65, "gpu.output.consumer.stalls", "count");
    pub static OUTPUT_CONSUMER_REUSES: Metric =
        Metric::counter(D, 66, "gpu.output.consumer.reuses", "count");

    /// A low-volume frame-binding transition. `outcome`: 1 a live frame
    /// replaced the placeholder, 2 the placeholder replaced a frame, 3
    /// explicit rejection. Frame-to-frame replacements are counted by
    /// `gpu.frame_binding.replacements`, not reported here. `exchange` and `sequence` identify
    /// the exchange and frame without exposing application epoch types.
    pub static FRAME_BINDING_TRANSITION: EventDescriptor = EventDescriptor::new(
        D,
        20,
        "gpu.frame_binding.transition",
        Severity::Info,
        &[F::u64("exchange"), F::u64("sequence"), F::u64("outcome")],
    );

    pub static SURFACE_LOST_EVENT: EventDescriptor =
        EventDescriptor::new(D, 1, "gpu.surface_lost", Severity::Warn, &[]);
    /// Fault. `reason`: 0 = unknown, 1 = destroyed.
    pub static DEVICE_LOST: EventDescriptor = EventDescriptor::new(
        D,
        2,
        "gpu.device_lost",
        Severity::Error,
        &[F::u64("reason")],
    );
    pub static DEVICE_RECOVERED: EventDescriptor =
        EventDescriptor::new(D, 3, "gpu.device_recovered", Severity::Info, &[]);
    /// Fault.
    pub static DEVICE_RECOVERY_FAILED: EventDescriptor =
        EventDescriptor::new(D, 4, "gpu.device_recovery_failed", Severity::Error, &[]);
    pub static SURFACE_SUSPENDED: EventDescriptor = EventDescriptor::new(
        D,
        5,
        "gpu.surface_suspended",
        Severity::Warn,
        &[F::u64("window")],
    );
    /// A frame a painter had recorded retained writes into was discarded;
    /// the painter rebuilds that target. Once per painter: `target` is the
    /// first target it happened to.
    pub static RETAINED_FRAME_DISCARDED: EventDescriptor = EventDescriptor::new(
        D,
        6,
        "gpu.retained_frame_discarded",
        Severity::Warn,
        &[F::u64("target")],
    );
    /// Fault: every frame slot is held by a recording that was never
    /// submitted, so waiting could never end. The new frame runs without a
    /// slot.
    pub static FRAME_SLOTS_EXHAUSTED: EventDescriptor =
        EventDescriptor::new(D, 7, "gpu.frame_slots_exhausted", Severity::Error, &[]);
    /// Fault: a submit waited past the submission budget's bound for its
    /// lane's oldest submission (one GPU job running for seconds) and went
    /// ahead over budget. `lane`: 0 = presentation, 1 = producer.
    pub static SUBMISSION_BUDGET_OVERRUN: EventDescriptor = EventDescriptor::new(
        D,
        8,
        "gpu.submission_budget_overrun",
        Severity::Warn,
        &[F::u64("lane")],
    );
    /// Precompiled Metal shader archive decompressions performed during
    /// pipeline initialization.
    pub static MSL_ARCHIVE_DECOMPRESSIONS: Metric =
        Metric::counter(D, 68, "gpu.shader.msl_decompressions", "count");
    histogram!(
        /// Wall time of each precompiled Metal shader archive decompression.
        pub MSL_ARCHIVE_DECOMPRESS_NS, D, 69, "gpu.shader.msl_decompress", "ns"
    );
    /// Uncompressed bytes produced by precompiled Metal shader archive
    /// decompressions.
    pub static MSL_ARCHIVE_DECOMPRESSED_BYTES: Metric =
        Metric::counter(D, 70, "gpu.shader.msl_decompressed_bytes", "bytes");
    /// Precompiled shader stage missing or rejected; fell back to runtime WGSL.
    pub static SHADER_PRECOMPILED_FALLBACK: EventDescriptor = EventDescriptor::new(
        D,
        30,
        "gpu.shader.precompiled_fallback",
        Severity::Warn,
        &[],
    );
    /// Built-in shader stage could not be loaded or compiled without WGSL fallback.
    pub static SHADER_BUILD_FAILED: EventDescriptor =
        EventDescriptor::new(D, 31, "gpu.shader.build_failed", Severity::Error, &[]);
    /// Custom `MaterialProgram` could not be compiled (e.g. `runtime-wgsl` disabled).
    pub static MATERIAL_REJECTED: EventDescriptor =
        EventDescriptor::new(D, 32, "gpu.material.rejected", Severity::Warn, &[]);
    /// No GPU adapter satisfies the required surface or downlevel capabilities.
    pub static ADAPTER_INCOMPATIBLE: EventDescriptor =
        EventDescriptor::new(D, 33, "gpu.adapter.incompatible", Severity::Error, &[]);
    /// Requested surface or working target format lacked required capabilities and fell back.
    pub static FORMAT_FALLBACK: EventDescriptor =
        EventDescriptor::new(D, 34, "gpu.format.fallback", Severity::Warn, &[]);
}

pub mod window {
    use super::*;
    const D: Domain = Domain::WINDOW;

    pub static RESIZES: Metric = Metric::counter(D, 1, "window.resizes", "count");
    /// Shadow-body projections whose geometry and visibility were unchanged,
    /// so the native companion was intentionally left alone.
    pub static SHADOW_SYNC_SKIPPED: Metric =
        Metric::counter(D, 10, "window.shadow.sync_skipped", "count");
    /// Shadow-body projections that reached the platform companion update.
    pub static SHADOW_SYNC_APPLIED: Metric =
        Metric::counter(D, 11, "window.shadow.sync_applied", "count");
    // Desktop window shadow work (#215), recorded as the companion's counters
    // advance. A settled window raises none of them; a move raises only
    // `companion_moves` (Windows; AppKit moves a child window itself).
    /// Visual bodies that differed from the one the companion last followed.
    pub static SHADOW_SHAPE_REBUILDS: Metric =
        Metric::counter(D, 12, "window.shadow.shape_rebuilds", "count");
    /// Retained companion updates (geometry, paths, offsets) without raster.
    pub static SHADOW_EFFECT_UPDATES: Metric =
        Metric::counter(D, 13, "window.shadow.effect_updates", "count");
    /// Shadow images rasterized on the CPU (a style or scale change).
    pub static SHADOW_RASTERIZATIONS: Metric =
        Metric::counter(D, 14, "window.shadow.rasterizations", "count");
    /// Companion windows, surfaces or layers created.
    pub static SHADOW_RESOURCE_RECREATES: Metric =
        Metric::counter(D, 15, "window.shadow.resource_recreates", "count");
    pub static SHADOW_COMPANION_MOVES: Metric =
        Metric::counter(D, 16, "window.shadow.companion_moves", "count");
    pub static SHADOW_COMPANION_RESIZES: Metric =
        Metric::counter(D, 17, "window.shadow.companion_resizes", "count");
    histogram!(
        /// Host CPU time of each shadow apply or body sync that reached the
        /// platform. Not GPU or render-server time, which is not observable.
        pub SHADOW_PREPARE_NS, D, 18, "window.shadow.prepare", "ns");
    /// Monotonically incremented when a window's native input-region snapshot rebuilds.
    pub static INTERACTION_INPUT_REGION_REVISION: Metric = Metric::gauge(
        D,
        19,
        "window.interaction.input_region_revision",
        "revision",
    );
    /// Number of `InputRegionSnapshot` rebuilds from `HitIndex` and node intent.
    pub static INTERACTION_INPUT_REGION_REBUILDS: Metric =
        Metric::counter(D, 20, "window.interaction.input_region_rebuilds", "count");
    /// Candidate boxes inspected before front-to-back coalescing.
    pub static INTERACTION_INPUT_REGION_SOURCE_RECTS: Metric = Metric::gauge(
        D,
        21,
        "window.interaction.input_region_source_rects",
        "count",
    );
    /// Coalesced disjoint rectangles emitted in `InputRegionSnapshot`.
    pub static INTERACTION_INPUT_REGION_MERGED_RECTS: Metric = Metric::gauge(
        D,
        22,
        "window.interaction.input_region_merged_rects",
        "count",
    );
    /// Native OS input-region / hit-test sync operations applied by the backend.
    pub static INTERACTION_NATIVE_REGION_UPDATES: Metric =
        Metric::counter(D, 23, "window.interaction.native_region_updates", "count");
    histogram!(
        /// Host CPU time of each native input-region apply.
        pub INTERACTION_NATIVE_REGION_UPDATE_NS, D, 24, "window.interaction.native_region_update", "ns");
    pub static INTERACTION_HIT_TEST_CLIENT: Metric =
        Metric::counter(D, 25, "window.interaction.hit_test_client", "count");
    pub static INTERACTION_HIT_TEST_DRAG: Metric =
        Metric::counter(D, 26, "window.interaction.hit_test_drag", "count");
    pub static INTERACTION_HIT_TEST_RESIZE: Metric =
        Metric::counter(D, 27, "window.interaction.hit_test_resize", "count");
    pub static INTERACTION_HIT_TEST_PASSTHROUGH: Metric =
        Metric::counter(D, 28, "window.interaction.hit_test_passthrough", "count");

    pub static OPENED: EventDescriptor = EventDescriptor::new(
        D,
        1,
        "window.opened",
        Severity::Info,
        &[F::u64("window"), F::u64("width"), F::u64("height")],
    );
    pub static CLOSED: EventDescriptor =
        EventDescriptor::new(D, 2, "window.closed", Severity::Info, &[F::u64("window")]);
    pub static SCALE_FACTOR_CHANGED: EventDescriptor = EventDescriptor::new(
        D,
        3,
        "window.scale_factor_changed",
        Severity::Info,
        &[F::u64("window"), F::f64("scale")],
    );
    pub static OCCLUDED: EventDescriptor = EventDescriptor::new(
        D,
        4,
        "window.occluded",
        Severity::Debug,
        &[F::u64("window"), F::bool("occluded")],
    );
    /// Native screen color sampler failed or reported platform unsupport.
    pub static COLOR_SAMPLER_FAILED: EventDescriptor = EventDescriptor::new(
        D,
        5,
        "window.color_sampler.failed",
        Severity::Warn,
        &[F::u64("window"), F::bool("unsupported")],
    );
    /// A drag of files also carried URIs that name no file here, such as links
    /// or files on a host this platform has no path for. They are left out.
    pub static DRAG_URIS_SKIPPED: EventDescriptor = EventDescriptor::new(
        D,
        6,
        "window.drag.uris_skipped",
        Severity::Warn,
        &[F::u64("skipped"), F::u64("files")],
    );
}

pub mod host {
    use super::*;
    const D: Domain = Domain::HOST;

    histogram!(
        /// Wall time of one presented redraw: program messages, document
        /// flush, paint, submit, and present (which can wait for vsync).
        /// Not GPU time.
        pub REDRAW_NS, D, 1, "host.redraw", "ns");
    /// Every `HostFailure`, including the ones rate-limited out of the log.
    pub static FAILURES: Metric = Metric::counter(D, 2, "host.failures", "count");
    /// Frame periods a `FrameDemand::Continuous` window missed entirely.
    pub static FRAMES_DROPPED: Metric = Metric::counter(D, 3, "host.frames_dropped", "count");
    histogram!(
        /// Program messages waiting when a window drained its queue (only
        /// non-empty drains are sampled).
        pub MESSAGE_QUEUE_DEPTH, D, 4, "host.message_queue_depth", "count"
    );
    /// Due frames the host served itself because the paint it requested for
    /// them did not arrive within one frame period (Windows only).
    pub static FRAMES_SERVED_WITHOUT_PAINT: Metric =
        Metric::counter(D, 5, "host.frames_served_without_paint", "count");

    // Latest per-stage wall times, sampled only with diagnostics metrics enabled.
    // These are host-thread observations, not GPU execution durations.
    pub static PRESENTATION_PREPARE_NS: Metric =
        Metric::gauge(D, 40, "host.presentation.latest.prepare", "ns");
    pub static PRESENTATION_SETTLE_NS: Metric =
        Metric::gauge(D, 41, "host.presentation.latest.settle", "ns");
    pub static PRESENTATION_RESERVE_NS: Metric =
        Metric::gauge(D, 42, "host.presentation.latest.reserve", "ns");
    pub static PRESENTATION_ACQUIRE_NS: Metric =
        Metric::gauge(D, 43, "host.presentation.latest.acquire", "ns");
    pub static PRESENTATION_RESOURCES_NS: Metric =
        Metric::gauge(D, 44, "host.presentation.latest.resources", "ns");
    pub static PRESENTATION_PLAN_NS: Metric =
        Metric::gauge(D, 45, "host.presentation.latest.plan", "ns");
    pub static PRESENTATION_ENCODE_NS: Metric =
        Metric::gauge(D, 46, "host.presentation.latest.encode", "ns");
    pub static PRESENTATION_SUBMIT_NS: Metric =
        Metric::gauge(D, 47, "host.presentation.latest.submit", "ns");
    pub static PRESENTATION_POST_SUBMIT_NS: Metric =
        Metric::gauge(D, 48, "host.presentation.latest.post_submit", "ns");
    pub static PRESENTATION_PRESENT_NS: Metric =
        Metric::gauge(D, 49, "host.presentation.latest.present", "ns");
    pub static PRESENTATION_FINISH_NS: Metric =
        Metric::gauge(D, 50, "host.presentation.latest.finish", "ns");

    /// Fault, at most once per second per `kind` (see [`FAILURES`] for the
    /// full count). `kind` is the `HostFailure` variant's stable code.
    pub static FAILURE: EventDescriptor = EventDescriptor::new(
        D,
        1,
        "host.failure",
        Severity::Error,
        &[F::u64("window"), F::u64("kind")],
    );
    /// Fault: the host could not start or its event loop failed.
    pub static RUN_FAILED: EventDescriptor =
        EventDescriptor::new(D, 2, "host.run_failed", Severity::Fatal, &[]);
    pub static EVENT_LOOP_EXITED: EventDescriptor =
        EventDescriptor::new(D, 3, "host.event_loop_exited", Severity::Info, &[]);

    /// A startup milestone (Issue #225). `phase`: 0 entry, 1 splash
    /// committed, 2 ui ready, 3 takeover requested, 4 takeover frame
    /// presented, 5 handoff completed, 6 splash released. `elapsed_ns` is
    /// from the host's entry, not from process creation; phase 1 is the CPU
    /// side of the compositor request, not a time the logo was on screen.
    pub static STARTUP_PHASE: EventDescriptor = EventDescriptor::new(
        D,
        4,
        "host.startup_phase",
        Severity::Info,
        &[F::u64("phase"), F::u64("elapsed_ns")],
    );
    /// What the platform did with the Early Splash request. `outcome`:
    /// 0 animated, 1 static, 2 skipped, 3 failed (`SplashOutcome::code`).
    pub static SPLASH_OUTCOME: EventDescriptor = EventDescriptor::new(
        D,
        5,
        "host.splash_outcome",
        Severity::Info,
        &[F::u64("outcome")],
    );
    /// Fault: startup ended before `UiReady` (no device, no window, ...).
    pub static STARTUP_FAILED: EventDescriptor =
        EventDescriptor::new(D, 6, "host.startup_failed", Severity::Error, &[]);

    /// Longest single event-loop callback between host entry and handoff.
    /// (ID 5 belongs to `FRAMES_SERVED_WITHOUT_PAINT`; append at free ID 9.)
    pub static STARTUP_LONGEST_BLOCK_NS: Metric =
        Metric::gauge(D, 9, "host.startup.longest_block", "ns");
    /// Reading a packaged Early Splash logo out of the package's
    /// `early-splash` pack, on the event thread before the window is shown.
    pub static STARTUP_SPLASH_LOGO_READ_NS: Metric =
        Metric::gauge(D, 6, "host.startup.splash_logo_read", "ns");
    /// Selecting the adapter and creating the device on the startup thread.
    pub static STARTUP_DEVICE_REQUEST_NS: Metric =
        Metric::gauge(D, 7, "host.startup.device_request", "ns");
    /// Building the primary scene painter, its pipeline compiles included,
    /// on the startup thread once the device exists.
    pub static STARTUP_PAINTER_BUILD_NS: Metric =
        Metric::gauge(D, 8, "host.startup.painter_build", "ns");
    /// Fault: a packaged Early Splash logo could not be read; the application
    /// starts without a splash. `code` is `SplashPackageError::code`; the
    /// message names the URL and the reason.
    pub static SPLASH_LOGO_FAILED: EventDescriptor = EventDescriptor::new(
        D,
        7,
        "host.splash_logo_failed",
        Severity::Warn,
        &[F::u64("code")],
    );
    /// Fault: a task queued with `RuntimeProgramContext::run_task` panicked.
    /// Its message is dropped and its worker keeps serving the queue; the
    /// message names the panic payload (the panic hook records the location).
    pub static TASK_PANICKED: EventDescriptor =
        EventDescriptor::new(D, 8, "host.task_panicked", Severity::Error, &[]);
    /// Fault: the system refused what a single instance needs, and the
    /// application runs without it. The message carries the reason.
    pub static SINGLE_INSTANCE_UNAVAILABLE: EventDescriptor = EventDescriptor::new(
        D,
        9,
        "host.single_instance_unavailable",
        Severity::Warn,
        &[],
    );
    /// Fault: the program handles quit requests and the system cannot hand
    /// them to it, so it ends the application without asking. The message
    /// carries the reason.
    pub static QUIT_REQUESTS_UNAVAILABLE: EventDescriptor =
        EventDescriptor::new(D, 10, "host.quit_requests_unavailable", Severity::Warn, &[]);
    /// Fault: for several turns of the event loop the program and the host
    /// kept answering each other's window events and commands. The rest of
    /// the application goes on meanwhile. Reported once per exchange;
    /// `window` is the latest one involved, and the message lists the latest
    /// events and commands, oldest first, each with its window.
    pub static WINDOW_EVENTS_UNSETTLED: EventDescriptor = EventDescriptor::new(
        D,
        11,
        "host.window_events_unsettled",
        Severity::Warn,
        &[F::u64("window")],
    );
}

pub mod persistence {
    use super::*;
    const D: Domain = Domain::HOST;
    pub static PENDING_GENERATION: Metric =
        Metric::gauge(D, 20, "persistence.pending_generation", "generation");
    pub static WRITES_STARTED: Metric =
        Metric::counter(D, 21, "persistence.writes_started", "count");
    pub static WRITES_COMPLETED: Metric =
        Metric::counter(D, 22, "persistence.writes_completed", "count");
    pub static WRITES_COALESCED: Metric =
        Metric::counter(D, 23, "persistence.writes_coalesced", "count");
    pub static BYTES_WRITTEN: Metric = Metric::counter(D, 24, "persistence.bytes_written", "bytes");
    pub static FLUSH_NS: Metric = Metric::histogram(D, 25, "persistence.flush", "ns", {
        static CELLS: HistogramCells = HistogramCells::new();
        &CELLS
    });
    pub static ENCODED_BYTES: Metric = Metric::counter(D, 31, "persistence.encoded_bytes", "bytes");
    pub static FAILURE: EventDescriptor =
        EventDescriptor::new(D, 20, "persistence.failure", Severity::Warn, &[]);
    /// A bounded flush gave up waiting; the write may still land later, or be
    /// lost if the process exits first.
    pub static FLUSH_TIMED_OUT: EventDescriptor =
        EventDescriptor::new(D, 21, "persistence.flush_timed_out", Severity::Warn, &[]);
    pub static RESTORE_HITS: Metric = Metric::counter(D, 26, "persistence.restore_hits", "count");
    pub static RESTORE_MISSES: Metric =
        Metric::counter(D, 27, "persistence.restore_misses", "count");
    pub static MIGRATIONS: Metric = Metric::counter(D, 28, "persistence.migrations", "count");
    pub static SCHEMA_MISMATCHES: Metric =
        Metric::counter(D, 29, "persistence.schema_mismatches", "count");
    pub static CORRUPTIONS: Metric = Metric::counter(D, 30, "persistence.corruptions", "count");
}

pub mod diagnostics {
    use super::*;
    const D: Domain = Domain::DIAGNOSTICS;

    /// Fault written by the panic hook; the message carries thread,
    /// location, and payload.
    pub static PANIC: EventDescriptor =
        EventDescriptor::new(D, 1, "diagnostics.panic", Severity::Fatal, &[]);
    /// Fault: the watched event-loop thread has been inside one callback for
    /// `elapsed_ms` (see [`crate::stall`]). `report` counts the reports of
    /// this stall from 1; `cpu_permille` is how much of one core the thread
    /// used since the watchdog saw the callback start (`u64::MAX` when the
    /// platform cannot tell). The message names the callback and carries
    /// stack samples where the platform can take them.
    pub static MAIN_THREAD_STALLED: EventDescriptor = EventDescriptor::new(
        D,
        2,
        "diagnostics.main_thread_stalled",
        Severity::Error,
        &[
            F::u64("elapsed_ms"),
            F::u64("report"),
            F::u64("cpu_permille"),
        ],
    );
    /// A reported stall ended: the callback returned after `stalled_ms`.
    pub static MAIN_THREAD_RECOVERED: EventDescriptor = EventDescriptor::new(
        D,
        3,
        "diagnostics.main_thread_recovered",
        Severity::Warn,
        &[F::u64("stalled_ms")],
    );
    /// Fault recorded at start-up for each earlier session of the app that
    /// never shut down (its run marker was left behind): killed, powered
    /// off, or crashed. The message has the session's version, times, any
    /// native exception its crash writer recorded, and its crash snapshot.
    pub static UNCLEAN_EXIT: EventDescriptor = EventDescriptor::new(
        D,
        4,
        "diagnostics.unclean_exit",
        Severity::Error,
        &[
            F::u64("session_id"),
            F::u64("pid"),
            F::u64("start_unix_ns"),
            F::u64("last_write_unix_ns"),
        ],
    );
    /// Fault written by the native crash handler (Windows x64): an unhandled
    /// exception (`code` is the NTSTATUS, `address` where it was raised) or
    /// C `abort()` (`code` 0x40000015, STATUS_FATAL_APP_EXIT). `os_thread`
    /// is the crashed thread's OS id. The message carries the stack of the crashed thread.
    pub static NATIVE_CRASH: EventDescriptor = EventDescriptor::new(
        D,
        5,
        "diagnostics.native_crash",
        Severity::Fatal,
        &[F::u64("code"), F::u64("address"), F::u64("os_thread")],
    );
}

pub mod resource {
    use super::*;
    const D: Domain = Domain::RESOURCE;

    histogram!(
        /// Opening one pack: header, signature, TOC hash and authentication.
        pub PACK_MOUNT_NS, D, 1, "resource.pack.mount", "ns");
    histogram!(pub PACK_TOC_BYTES, D, 2, "resource.pack.toc_bytes", "bytes");
    histogram!(
        /// One packaged entry read end to end (I/O, authentication,
        /// decompression, hash). Reads happen on cache misses of the image,
        /// font and stylesheet loaders, never per frame.
        pub ENTRY_READ_NS, D, 3, "resource.entry.read", "ns");
    histogram!(pub ENTRY_AUTH_NS, D, 4, "resource.entry.auth", "ns");
    histogram!(pub ENTRY_DECOMPRESS_NS, D, 5, "resource.entry.decompress", "ns");
    pub static BYTES_READ: Metric = Metric::counter(D, 6, "resource.bytes_read", "bytes");
    pub static READS: Metric = Metric::counter(D, 7, "resource.reads", "count");
    pub static MISSES: Metric = Metric::counter(D, 8, "resource.misses", "count");
    /// Signature, hash or authentication failures: tampering or corruption.
    pub static INTEGRITY_FAILURES: Metric =
        Metric::counter(D, 9, "resource.integrity_failures", "count");

    pub static PACK_MOUNTED: EventDescriptor = EventDescriptor::new(
        D,
        1,
        "resource.pack_mounted",
        Severity::Info,
        &[
            F::u64("entries"),
            F::u64("toc_bytes"),
            F::bool("encrypted"),
            F::bool("signed"),
        ],
    );
    /// Fault: a pack the manifest lists could not be opened. `code` is
    /// `nana_package::PackError::code`; the message names the pack.
    pub static PACK_OPEN_FAILED: EventDescriptor = EventDescriptor::new(
        D,
        2,
        "resource.pack_open_failed",
        Severity::Error,
        &[F::u64("code")],
    );
    /// Fault: an entry failed verification (at most once per pack).
    pub static INTEGRITY_FAILED: EventDescriptor = EventDescriptor::new(
        D,
        3,
        "resource.integrity_failed",
        Severity::Error,
        &[F::u64("code")],
    );
    /// An `http(s)://` image or resource fetch was requested without `http-fetch`
    /// enabled and no custom `FetchHost` provided.
    pub static FETCH_UNAVAILABLE: EventDescriptor =
        EventDescriptor::new(D, 4, "resource.fetch_unavailable", Severity::Warn, &[]);
    /// A network or `FetchHost` resource fetch returned an error.
    pub static FETCH_FAILED: EventDescriptor =
        EventDescriptor::new(D, 5, "resource.fetch_failed", Severity::Warn, &[]);
    /// Decoding an image format (JPEG/GIF/WebP/SVG) failed because its optional
    /// codec feature (`image-codecs-extra` or `svg`) is disabled or unsupported.
    pub static IMAGE_CODEC_UNAVAILABLE: EventDescriptor = EventDescriptor::new(
        D,
        6,
        "resource.image_codec_unavailable",
        Severity::Warn,
        &[],
    );
    /// Locale-sensitive message formatting fell back to `PlainFormatter` because the `icu` feature is disabled.
    pub static ICU_UNAVAILABLE: EventDescriptor =
        EventDescriptor::new(D, 7, "resource.icu_unavailable", Severity::Warn, &[]);
}

pub mod package {
    use super::*;
    const D: Domain = Domain::PACKAGE;

    histogram!(pub MANIFEST_READ_NS, D, 1, "package.manifest.read", "ns");

    pub static MANIFEST_LOADED: EventDescriptor = EventDescriptor::new(
        D,
        1,
        "package.manifest_loaded",
        Severity::Info,
        &[F::u64("bytes"), F::u64("packs"), F::bool("signed")],
    );
    /// An installed or portable application without a package manifest.
    pub static MANIFEST_MISSING: EventDescriptor =
        EventDescriptor::new(D, 2, "package.manifest_missing", Severity::Warn, &[]);
    /// Fault: `code` is `nana_package::ManifestError::code`.
    pub static MANIFEST_INVALID: EventDescriptor = EventDescriptor::new(
        D,
        3,
        "package.manifest_invalid",
        Severity::Error,
        &[F::u64("code")],
    );
    /// Fault: the running binary's identity differs from the manifest's.
    pub static IDENTITY_MISMATCH: EventDescriptor =
        EventDescriptor::new(D, 4, "package.identity_mismatch", Severity::Error, &[]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn framework_event_and_metric_keys_and_names_are_unique() {
        let events: &[&EventDescriptor] = &[
            &runtime::REACTIVE_DID_NOT_SETTLE,
            &runtime::REACTIVE_DISPOSED_ACCESS,
            &runtime::REACTIVE_STATIC_DEPS_MISMATCH,
            &runtime::VIEW_ERROR_UNHANDLED,
            &runtime::VIEW_CONTAINER_QUERY_UNSUPPORTED,
            &runtime::VIEW_CONDITIONAL_CLASS_DROPPED,
            &runtime::SNIPPET_TRANSFORM_UNAVAILABLE,
            &runtime::DRAG_CONTENT_TOO_LARGE,
            &text::ATLAS_PAGE_OPENED,
            &text::ATLAS_BUDGET_EXHAUSTED,
            &text::ATLAS_COMPACTED,
            &text::INSTANCE_LIMIT_EXCEEDED,
            &text::I18N_MESSAGE_MISSING,
            &text::I18N_PATTERN_INVALID,
            &text::I18N_ARGUMENT_INVALID,
            &gpu::OUTPUT_TRACE_ROUTE,
            &gpu::OUTPUT_TRACE_TARGET,
            &gpu::OUTPUT_TRACE_VERSION,
            &gpu::OUTPUT_TRACE_WORK,
            &gpu::OUTPUT_TRACE_WAIT,
            &gpu::OUTPUT_TRACE_RECREATE,
            &gpu::OUTPUT_TRACE_TRANSPORT,
            &gpu::OUTPUT_TRACE_PRODUCER,
            &gpu::OUTPUT_TRACE_STATE,
            &gpu::FRAME_BINDING_TRANSITION,
            &gpu::SURFACE_LOST_EVENT,
            &gpu::DEVICE_LOST,
            &gpu::DEVICE_RECOVERED,
            &gpu::DEVICE_RECOVERY_FAILED,
            &gpu::SURFACE_SUSPENDED,
            &gpu::RETAINED_FRAME_DISCARDED,
            &gpu::FRAME_SLOTS_EXHAUSTED,
            &gpu::SUBMISSION_BUDGET_OVERRUN,
            &gpu::SHADER_PRECOMPILED_FALLBACK,
            &gpu::SHADER_BUILD_FAILED,
            &gpu::MATERIAL_REJECTED,
            &gpu::ADAPTER_INCOMPATIBLE,
            &gpu::FORMAT_FALLBACK,
            &window::OPENED,
            &window::CLOSED,
            &window::SCALE_FACTOR_CHANGED,
            &window::OCCLUDED,
            &window::COLOR_SAMPLER_FAILED,
            &window::DRAG_URIS_SKIPPED,
            &host::FAILURE,
            &host::RUN_FAILED,
            &host::EVENT_LOOP_EXITED,
            &host::STARTUP_PHASE,
            &host::SPLASH_OUTCOME,
            &host::STARTUP_FAILED,
            &host::SPLASH_LOGO_FAILED,
            &host::TASK_PANICKED,
            &host::QUIT_REQUESTS_UNAVAILABLE,
            &host::WINDOW_EVENTS_UNSETTLED,
            &persistence::FAILURE,
            &persistence::FLUSH_TIMED_OUT,
            &diagnostics::PANIC,
            &diagnostics::MAIN_THREAD_STALLED,
            &diagnostics::MAIN_THREAD_RECOVERED,
            &diagnostics::UNCLEAN_EXIT,
            &diagnostics::NATIVE_CRASH,
            &resource::PACK_MOUNTED,
            &resource::PACK_OPEN_FAILED,
            &resource::INTEGRITY_FAILED,
            &resource::FETCH_UNAVAILABLE,
            &resource::FETCH_FAILED,
            &resource::IMAGE_CODEC_UNAVAILABLE,
            &resource::ICU_UNAVAILABLE,
            &package::MANIFEST_LOADED,
            &package::MANIFEST_MISSING,
            &package::MANIFEST_INVALID,
            &package::IDENTITY_MISMATCH,
        ];

        let metrics: &[&Metric] = &[
            &runtime::FRAME_CPU_NS,
            &runtime::FLUSHES,
            &runtime::FLUSH_PASSES,
            &runtime::FLUSH_DID_NOT_SETTLE,
            &runtime::FLUSH_FAILED,
            &runtime::STAGE_INPUT_NS,
            &runtime::STAGE_RECONCILE_NS,
            &runtime::STAGE_STYLE_NS,
            &runtime::STAGE_TEXT_SHAPE_NS,
            &runtime::STAGE_LAYOUT_NS,
            &runtime::STAGE_HIT_TEST_NS,
            &runtime::STAGE_ACCESSIBILITY_NS,
            &runtime::STAGE_ANIMATION_NS,
            &runtime::STAGE_EXTRACT_NS,
            &runtime::INPUT_EVENTS,
            &runtime::INPUT_COALESCED,
            &runtime::INPUT_PAYLOAD_BYTES,
            &runtime::INPUT_ROUTE_REJECTED,
            &runtime::INPUT_CLIP_REJECTIONS,
            &runtime::INPUT_ROUTE_NS,
            &runtime::INPUT_HIT_TESTS,
            &runtime::INPUT_ROUTED_DISPATCHES,
            &runtime::INPUT_FOCUS_CHANGES,
            &runtime::INPUT_CAPTURE_CHANGES,
            &runtime::INPUT_HOVER_CHANGES,
            &runtime::REACTIVE_FLUSHES,
            &runtime::REACTIVE_SIGNAL_WRITES,
            &runtime::REACTIVE_EFFECTS_RUN,
            &runtime::REACTIVE_NODES_PATCHED,
            &runtime::REACTIVE_COMMITS,
            &runtime::REACTIVE_FLUSH_NS,
            &runtime::PAINT_MASK_UNSUPPORTED,
            &runtime::STYLE_NODES_RESOLVED,
            &runtime::HIT_TEST_NODES_REBUILT,
            &runtime::SCENE_NODES_EXTRACTED,
            &runtime::SCENE_NODES_CHANGED,
            &runtime::THEME_DEPENDENCY_SKIPPED,
            &runtime::RESOLVED_STYLE_UNCHANGED,
            &runtime::THEME_MOTION_POLICY_INVALIDATIONS,
            &runtime::THEME_SCOPE_CACHE_HITS,
            &runtime::THEME_SCOPE_CACHE_MISSES,
            &runtime::FOCUS_TRAP_ENTERS,
            &runtime::FOCUS_TRAP_EXITS,
            &runtime::FOCUS_TRAPS_ACTIVE,
            &runtime::FOCUS_NAVIGATION_QUERIES,
            &runtime::FOCUS_NAVIGATION_CANDIDATES,
            &layout::PASS_NS,
            &layout::INVOCATIONS,
            &layout::FULL_INVOCATIONS,
            &layout::DIRTY_ROOTS,
            &layout::BOXES_LAID_OUT,
            &layout::DYNAMIC_SOLVES,
            &layout::DYNAMIC_ENVELOPE_REBUILDS,
            &layout::DYNAMIC_BUDGET_FALLBACKS,
            &layout::MEASURE_NODES,
            &layout::PLACEMENT_NODES,
            &text::SHAPE_HITS,
            &text::SHAPE_MISSES,
            &text::LAYOUT_HITS,
            &text::LAYOUT_MISSES,
            &text::GLYPHS_RESOLVED,
            &text::ATLAS_EVICTIONS,
            &text::ATLAS_BUDGET_REFUSALS,
            &text::INSTANCE_LIMIT_FRAMES,
            &gpu::UPLOAD_BYTES,
            &gpu::DRAW_CALLS,
            &gpu::FRAMES_PRESENTED,
            &gpu::FRAMES_SKIPPED,
            &gpu::SUBMIT_NS,
            &gpu::BUFFER_REALLOCATIONS,
            &gpu::SURFACE_OUTDATED,
            &gpu::SURFACE_LOST,
            &gpu::SURFACE_TIMEOUT,
            &gpu::COMPLETION_NS,
            &gpu::FRAMES_DISCARDED,
            &gpu::TRANSIENT_POOL_HITS,
            &gpu::TRANSIENT_POOL_MISSES,
            &gpu::PIPELINE_REGISTRY_HITS,
            &gpu::PIPELINE_REGISTRY_MISSES,
            &gpu::FRAME_SLOT_STALLS,
            &gpu::RETIRED_RESOURCES,
            &gpu::REALIZATION_HITS,
            &gpu::REALIZATION_MISSES,
            &gpu::UPLOAD_WRITES,
            &gpu::UPLOAD_COPIES,
            &gpu::UPLOAD_FLUSHES,
            &gpu::UPLOAD_RING_ALLOCATIONS,
            &gpu::UPLOAD_RING_WAITS,
            &gpu::FRAME_SLOT_WAITS,
            &gpu::SUBMISSION_BUDGET_WAITS,
            &gpu::PRESENTATION_LOCK_WAIT_NS,
            &gpu::PRESENTATION_QUEUE_NS,
            &gpu::PRODUCER_LOCK_WAIT_NS,
            &gpu::PRODUCER_QUEUE_NS,
            &gpu::WINDOW_PRESENT_LOCK_WAIT_NS,
            &gpu::WINDOW_PRESENT_NS,
            &gpu::NATIVE_PRESENT_LOCK_WAIT_NS,
            &gpu::NATIVE_PRESENT_NS,
            &gpu::NATIVE_PRESENT_SKIPPED,
            &gpu::FRAME_BINDING_REPLACEMENT_GAPS,
            &gpu::FRAME_BINDING_PLACEHOLDER_BINDS,
            &gpu::FRAME_BINDING_REPLACEMENTS,
            &gpu::FRAME_BINDING_REJECTIONS,
            &gpu::OUTPUT_EXTRA_PASSES,
            &gpu::OUTPUT_GPU_COPIES,
            &gpu::OUTPUT_TARGET_RECREATES,
            &gpu::OUTPUT_CONTENT_REVISIONS,
            &gpu::OUTPUT_IDLE_REUSE_FRAMES,
            &gpu::OUTPUT_RESOLVES,
            &gpu::OUTPUT_GPU_COPY_BYTES,
            &gpu::OUTPUT_GPU_CONVERT_PASSES,
            &gpu::OUTPUT_PLAN_REBUILDS,
            &gpu::OUTPUT_UI_RENDERS,
            &gpu::OUTPUT_SUBMISSIONS,
            &gpu::OUTPUT_CPU_READBACKS,
            &gpu::OUTPUT_DEFERRED,
            &gpu::OUTPUT_CONSUMER_PASSES,
            &gpu::OUTPUT_CONSUMER_COPIES,
            &gpu::OUTPUT_CONSUMER_COPY_BYTES,
            &gpu::OUTPUT_CONSUMER_READBACKS,
            &gpu::OUTPUT_CONSUMER_DEFERRED,
            &gpu::OUTPUT_CONSUMER_SUBMISSIONS,
            &gpu::OUTPUT_CONSUMER_WAITS,
            &gpu::OUTPUT_CONSUMER_STALLS,
            &gpu::OUTPUT_CONSUMER_REUSES,
            &gpu::MSL_ARCHIVE_DECOMPRESSIONS,
            &gpu::MSL_ARCHIVE_DECOMPRESS_NS,
            &gpu::MSL_ARCHIVE_DECOMPRESSED_BYTES,
            &window::RESIZES,
            &window::SHADOW_SYNC_SKIPPED,
            &window::SHADOW_SYNC_APPLIED,
            &window::SHADOW_SHAPE_REBUILDS,
            &window::SHADOW_EFFECT_UPDATES,
            &window::SHADOW_RASTERIZATIONS,
            &window::SHADOW_RESOURCE_RECREATES,
            &window::SHADOW_COMPANION_MOVES,
            &window::SHADOW_COMPANION_RESIZES,
            &window::SHADOW_PREPARE_NS,
            &window::INTERACTION_INPUT_REGION_REVISION,
            &window::INTERACTION_INPUT_REGION_REBUILDS,
            &window::INTERACTION_INPUT_REGION_SOURCE_RECTS,
            &window::INTERACTION_INPUT_REGION_MERGED_RECTS,
            &window::INTERACTION_NATIVE_REGION_UPDATES,
            &window::INTERACTION_NATIVE_REGION_UPDATE_NS,
            &window::INTERACTION_HIT_TEST_CLIENT,
            &window::INTERACTION_HIT_TEST_DRAG,
            &window::INTERACTION_HIT_TEST_RESIZE,
            &window::INTERACTION_HIT_TEST_PASSTHROUGH,
            &host::REDRAW_NS,
            &host::FAILURES,
            &host::FRAMES_DROPPED,
            &host::MESSAGE_QUEUE_DEPTH,
            &host::FRAMES_SERVED_WITHOUT_PAINT,
            &host::PRESENTATION_PREPARE_NS,
            &host::PRESENTATION_SETTLE_NS,
            &host::PRESENTATION_RESERVE_NS,
            &host::PRESENTATION_ACQUIRE_NS,
            &host::PRESENTATION_RESOURCES_NS,
            &host::PRESENTATION_PLAN_NS,
            &host::PRESENTATION_ENCODE_NS,
            &host::PRESENTATION_SUBMIT_NS,
            &host::PRESENTATION_POST_SUBMIT_NS,
            &host::PRESENTATION_PRESENT_NS,
            &host::PRESENTATION_FINISH_NS,
            &host::STARTUP_LONGEST_BLOCK_NS,
            &host::STARTUP_SPLASH_LOGO_READ_NS,
            &host::STARTUP_DEVICE_REQUEST_NS,
            &host::STARTUP_PAINTER_BUILD_NS,
            &persistence::PENDING_GENERATION,
            &persistence::WRITES_STARTED,
            &persistence::WRITES_COMPLETED,
            &persistence::WRITES_COALESCED,
            &persistence::BYTES_WRITTEN,
            &persistence::FLUSH_NS,
            &persistence::ENCODED_BYTES,
            &persistence::RESTORE_HITS,
            &persistence::RESTORE_MISSES,
            &persistence::MIGRATIONS,
            &persistence::SCHEMA_MISMATCHES,
            &persistence::CORRUPTIONS,
            &resource::PACK_MOUNT_NS,
            &resource::PACK_TOC_BYTES,
            &resource::ENTRY_READ_NS,
            &resource::ENTRY_AUTH_NS,
            &resource::ENTRY_DECOMPRESS_NS,
            &resource::BYTES_READ,
            &resource::READS,
            &resource::MISSES,
            &resource::INTEGRITY_FAILURES,
            &package::MANIFEST_READ_NS,
        ];

        let mut event_keys = HashMap::new();
        let mut event_names = HashMap::new();
        for event in events {
            assert!(
                event.domain.is_framework(),
                "framework event `{}` has non-framework domain {:?}",
                event.name,
                event.domain
            );
            if let Some(prev) = event_keys.insert(event.key(), event.name) {
                panic!(
                    "duplicate framework event key {:?}: `{prev}` and `{}`",
                    event.key(),
                    event.name
                );
            }
            if let Some(prev) = event_names.insert(event.name, event.key()) {
                panic!(
                    "duplicate framework event name `{}`: {:?} and {:?}",
                    event.name,
                    prev,
                    event.key()
                );
            }
        }

        let mut metric_keys = HashMap::new();
        let mut metric_names = HashMap::new();
        for metric in metrics {
            assert!(
                metric.descriptor.domain.is_framework(),
                "framework metric `{}` has non-framework domain {:?}",
                metric.descriptor.name,
                metric.descriptor.domain
            );
            if let Some(prev) = metric_keys.insert(metric.descriptor.key(), metric.descriptor.name)
            {
                panic!(
                    "duplicate framework metric key {:?}: `{prev}` and `{}`",
                    metric.descriptor.key(),
                    metric.descriptor.name
                );
            }
            if let Some(prev) = metric_names.insert(metric.descriptor.name, metric.descriptor.key())
            {
                panic!(
                    "duplicate framework metric name `{}`: {:?} and {:?}",
                    metric.descriptor.name,
                    prev,
                    metric.descriptor.key()
                );
            }
        }
    }
}
