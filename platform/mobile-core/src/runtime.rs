//! The retained document a mobile shell hosts.

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use nana_ui_core::{
    CompiledTheme, FlexDirection, LengthSpec, LogicalRect, SemanticColorRole, TOUCH_METRICS,
    ThemeAppearance, ThemeDefinition,
};
use nana_ui_headless::{NanaTextShaper, RuntimeAnimationClock, RuntimeDocument};
use nana_ui_platform::{
    CanonicalInputEvent, CommittedText, CompositionInput, CursorIcon, DataTransfer, DeviceId,
    EndpointGeneration, HostServiceError, HostServices, InputModifiers, InputPayload,
    InputSequence, InputSequencer, InputSourceId, KeyInput, PointerId, PointerInput, PointerPhase,
    PointerType, SharedClipboardHost, TextInputContext, read_shared_clipboard,
    read_shared_clipboard_transfer, shared_clipboard_change_count, write_shared_clipboard,
    write_shared_clipboard_transfer,
};
use nana_ui_runtime::view::{
    Mount, Signal, entity_ref, provide, signal, use_context, widget, with_refs,
};
use nana_ui_runtime::{
    AccessibilityAction, AccessibilityActionRequest, AccessibilityDelta, AccessibilityNode,
    AccessibilityUpdate, AppContext, DocumentId, Entity, FrameworkError, InputRouteError,
    LayoutViewport, List, ScrollPhysics, TextSelection,
};

use crate::schedule::FrameDemand;
use crate::viewport::MobileViewport;

/// What the native shell does for the document.
pub trait MobilePlatform {
    /// The focused editor changed, or its caret moved: show, update or hide
    /// the soft keyboard and the native text proxy (UIKit `UITextInput`,
    /// Android `InputConnection`). `None` hides them.
    fn set_text_input(&mut self, state: Option<&TextInputContext>);

    /// The system pasteboard, injected by the shell.
    fn clipboard(&self) -> SharedClipboardHost;
}

/// The system appearance the shell reads (`UITraitCollection` /
/// `UIAccessibility`, Android `Configuration` / `Settings.Global`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobileAppearance {
    pub dark: bool,
    /// The system text size: Dynamic Type or `fontScale`, 1.0 standard.
    pub text_scale: f32,
    /// Whether the user enabled Reduce Motion / disabled animator duration
    /// scale in system accessibility settings.
    pub reduced_motion: bool,
}

impl Default for MobileAppearance {
    fn default() -> Self {
        Self {
            dark: false,
            text_scale: 1.0,
            reduced_motion: false,
        }
    }
}

/// Read the reactive [`MobileViewport`] signal provided by
/// [`MobileRuntime::mount`] during a view build.
pub fn use_mobile_viewport() -> Option<Signal<MobileViewport>> {
    use_context::<Signal<MobileViewport>>()
}

/// Read the reactive [`MobileAppearance`] signal provided by
/// [`MobileRuntime::mount`] during a view build.
pub fn use_mobile_appearance() -> Option<Signal<MobileAppearance>> {
    use_context::<Signal<MobileAppearance>>()
}

/// The application's design system, installed with
/// [`MobileRuntime::set_theme`] in place of NanaUI's built-in light and dark
/// themes. Each definition is used as given, so one meant for touch starts
/// from [`TOUCH_METRICS`] (or keeps its control heights and insets) and
/// changes what its design decides.
#[derive(Debug, Clone)]
pub struct MobileTheme {
    pub light: ThemeDefinition,
    pub dark: ThemeDefinition,
    /// What the page behind the application's view paints, edge to edge
    /// under the safe area: `Background` by default, `Surface` for an app
    /// whose screens are one card with soft blocks on it.
    pub page: SemanticColorRole,
}

/// A [`MobileTheme`], compiled.
struct InstalledTheme {
    light: Arc<CompiledTheme>,
    dark: Arc<CompiledTheme>,
    page: SemanticColorRole,
}

/// One phase of the primary touch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchPhase {
    Down,
    Move,
    Up,
    Cancel,
}

/// The focused editor as the native text proxy mirrors it, byte offsets into
/// `text`: the committed text with the preedit in place of the range it
/// stands in for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextInputSnapshot {
    pub text: String,
    pub selection: (usize, usize),
    /// The marked (preedit) range, while composing.
    pub marked: Option<(usize, usize)>,
}

struct Services {
    platform: Box<dyn MobilePlatform>,
    clipboard: SharedClipboardHost,
}

impl HostServices for Services {
    fn set_cursor(&mut self, _cursor: CursorIcon) {}

    fn set_text_input(&mut self, state: Option<&TextInputContext>) {
        self.platform.set_text_input(state);
    }

    fn read_clipboard(&mut self) -> Result<Option<String>, HostServiceError> {
        read_shared_clipboard(&self.clipboard)
    }

    fn write_clipboard(&mut self, text: &str) -> Result<(), HostServiceError> {
        write_shared_clipboard(&self.clipboard, text)
    }

    fn read_clipboard_transfer(&mut self) -> Result<Option<DataTransfer>, HostServiceError> {
        read_shared_clipboard_transfer(&self.clipboard)
    }

    fn write_clipboard_transfer(
        &mut self,
        transfer: &DataTransfer,
    ) -> Result<(), HostServiceError> {
        write_shared_clipboard_transfer(&self.clipboard, transfer)
    }

    fn clipboard_change_count(&mut self) -> Result<u64, HostServiceError> {
        shared_clipboard_change_count(&self.clipboard)
    }
}

/// The shell's one input source.
const SOURCE: InputSourceId = InputSourceId(1);

const MAX_PENDING_ACCESSIBILITY_UPDATES: usize = 64;

/// One retained NanaUI document filling the surface. The application mounts
/// its view with [`Self::mount`] inside a root padded by the safe area.
pub struct MobileRuntime {
    document: RuntimeDocument,
    shaper: NanaTextShaper,
    sequencer: InputSequencer,
    services: Services,
    clock: RuntimeAnimationClock,
    viewport: MobileViewport,
    viewport_signal: Signal<MobileViewport>,
    appearance: MobileAppearance,
    appearance_signal: Signal<MobileAppearance>,
    applied: Option<(ThemeAppearance, f32, bool)>,
    theme: Option<InstalledTheme>,
    /// The root paints no background ([`Self::set_background_passthrough`]).
    passthrough: bool,
    root: Entity<List>,
    /// Active touch pointer ids; `primary_touch` stays immutable across each
    /// contact's `Down`..`Move`..`Up`/`Cancel` lifetime.
    active_touches: Vec<u64>,
    primary_touch: Option<u64>,
    /// Timestamp of the last observed touch activity (non-consuming).
    last_touch_at: Option<Instant>,
    ime_enabled: bool,
    /// Something changed that the last presented frame does not show.
    needs_present: bool,
    pending_accessibility: Vec<AccessibilityUpdate>,
    pending_accessibility_overflow: bool,
}

impl MobileRuntime {
    pub fn new(
        viewport: MobileViewport,
        appearance: MobileAppearance,
        platform: Box<dyn MobilePlatform>,
    ) -> Result<Self, FrameworkError> {
        let document_id = DocumentId::new(1).expect("mobile document id");
        let mut document = RuntimeDocument::new(document_id);
        document
            .context_mut()
            .bind_input_source(SOURCE, EndpointGeneration(1), document_id)
            .expect("a fresh mobile document binds its source");
        let mut viewport_signal = None;
        let mut appearance_signal = None;
        let (_, root) = document.context_mut().mount_view_root(document_id, || {
            let root = entity_ref();
            let vp = signal(viewport);
            let app = signal(appearance);
            provide(vp);
            provide(app);
            viewport_signal = Some(vp);
            appearance_signal = Some(app);
            with_refs(
                widget(root_host()).key("mobile-root").entity_ref(root),
                root,
            )
        })?;
        let viewport_signal = viewport_signal.expect("viewport signal initialized during mount");
        let appearance_signal =
            appearance_signal.expect("appearance signal initialized during mount");
        let clipboard = platform.clipboard();
        let mut runtime = Self {
            document,
            shaper: NanaTextShaper::default(),
            sequencer: InputSequencer::new(SOURCE, EndpointGeneration(1)),
            services: Services {
                platform,
                clipboard,
            },
            clock: RuntimeAnimationClock::now(),
            viewport,
            viewport_signal,
            appearance,
            appearance_signal,
            applied: None,
            theme: None,
            passthrough: false,
            root,
            active_touches: Vec::new(),
            primary_touch: None,
            last_touch_at: None,
            ime_enabled: false,
            needs_present: true,
            pending_accessibility: Vec::new(),
            pending_accessibility_overflow: false,
        };
        runtime.pad_root()?;
        runtime.flush()?;
        Ok(runtime)
    }

    /// Mount the application's view inside the root; what it returns is the
    /// view's refs. Provides the reactive [`MobileViewport`] and
    /// [`MobileAppearance`] signals so views can read them via
    /// [`use_mobile_viewport`] and [`use_mobile_appearance`].
    pub fn mount<M: Mount>(
        &mut self,
        view: impl FnOnce() -> M,
    ) -> Result<M::Output, FrameworkError> {
        let root = self.root.stable_id();
        let viewport_signal = self.viewport_signal;
        let appearance_signal = self.appearance_signal;
        let output = self.document.context_mut().mount_view(root, move || {
            provide(viewport_signal);
            provide(appearance_signal);
            view()
        })?;
        self.needs_present = true;
        self.flush()?;
        Ok(output)
    }

    pub fn viewport(&self) -> MobileViewport {
        self.viewport
    }

    /// Reactive handle to the current viewport (size, scale, safe area).
    pub fn viewport_signal(&self) -> Signal<MobileViewport> {
        self.viewport_signal
    }

    pub fn appearance(&self) -> MobileAppearance {
        self.appearance
    }

    /// Reactive handle to the current system appearance (dark mode, text
    /// scale, reduced motion).
    pub fn appearance_signal(&self) -> Signal<MobileAppearance> {
        self.appearance_signal
    }

    /// Timestamp of the last observed touch activity, regardless of whether a
    /// widget consumed the touch.
    pub fn last_touch_at(&self) -> Option<Instant> {
        self.last_touch_at
    }

    /// Record touch activity at `at` without routing or consuming input (for
    /// example touches observed on native overlays above the surface).
    pub fn note_touch_activity(&mut self, at: Instant) {
        self.last_touch_at = Some(at);
    }

    pub fn set_viewport(&mut self, viewport: MobileViewport) -> Result<(), FrameworkError> {
        if viewport == self.viewport {
            return Ok(());
        }
        let padding_changed = viewport.logical_safe_area() != self.viewport.logical_safe_area();
        self.viewport = viewport;
        self.viewport_signal.try_update(|slot| *slot = viewport);
        self.needs_present = true;
        if padding_changed {
            self.pad_root()?;
        }
        Ok(())
    }

    pub fn set_appearance(&mut self, appearance: MobileAppearance) {
        if appearance != self.appearance {
            self.appearance = appearance;
            self.appearance_signal.try_update(|slot| *slot = appearance);
            self.needs_present = true;
        }
    }

    /// Which platform's touch scrolling the document follows: iOS
    /// deceleration and rubber band, or Android's `OverScroller` fling.
    pub fn set_scroll_physics(&mut self, physics: ScrollPhysics) {
        self.document.context_mut().set_scroll_physics(physics);
    }

    /// For a transparent surface over native layers: the root paints no
    /// background, so what the page leaves empty shows the layers below. The
    /// shell then paints [`Self::background_rgba`] under those layers itself,
    /// and the page looks as it does opaque.
    pub fn set_background_passthrough(&mut self, passthrough: bool) -> Result<(), FrameworkError> {
        self.passthrough = passthrough;
        self.paint_root()
    }

    /// Install the application's design system. Both definitions compile
    /// here, so one that does not is refused and the previous theme stays.
    pub fn set_theme(&mut self, theme: MobileTheme) -> Result<(), FrameworkError> {
        let compile = |definition: ThemeDefinition| {
            definition
                .compile()
                .map(Arc::new)
                .map_err(|_| FrameworkError::InvalidInput)
        };
        self.theme = Some(InstalledTheme {
            light: compile(theme.light)?,
            dark: compile(theme.dark)?,
            page: theme.page,
        });
        self.applied = None;
        self.paint_root()
    }

    /// The page's background for the current appearance, as sRGB RGBA in
    /// `0..=1`.
    pub fn background_rgba(&self) -> Result<[f32; 4], FrameworkError> {
        let theme = self.compiled(theme_appearance(self.appearance))?;
        Ok(theme.style_model().color(self.page_role()).as_rgba_array())
    }

    fn page_role(&self) -> SemanticColorRole {
        self.theme
            .as_ref()
            .map_or(SemanticColorRole::Background, |theme| theme.page)
    }

    fn compiled(&self, mode: ThemeAppearance) -> Result<Arc<CompiledTheme>, FrameworkError> {
        match (&self.theme, mode) {
            (Some(theme), ThemeAppearance::Light) => Ok(Arc::clone(&theme.light)),
            (Some(theme), _) => Ok(Arc::clone(&theme.dark)),
            (None, mode) => touch_theme(mode),
        }
    }

    fn paint_root(&mut self) -> Result<(), FrameworkError> {
        let background = (!self.passthrough).then_some(self.page_role());
        self.document
            .context_mut()
            .update_component(self.root, move |root, _| {
                root.style.set_background(background);
            })?;
        self.needs_present = true;
        self.flush()?;
        Ok(())
    }

    /// Something outside the document changed what it shows (a host texture
    /// the shell invalidated, a new surface): present the next frame.
    pub fn request_present(&mut self) {
        self.needs_present = true;
    }

    pub fn document(&self) -> &RuntimeDocument {
        &self.document
    }

    /// The application's context: signals, stores, focus.
    pub fn context_mut(&mut self) -> &mut AppContext {
        self.needs_present = true;
        self.document.context_mut()
    }

    /// When the display link should fire next.
    pub fn frame_demand(&self) -> FrameDemand {
        let context = self.document.context();
        let dirty = self.needs_present
            || context.has_pending_reactive()
            || context.world().has_pending_work()
            || self.document.compositor_needs_tick();
        if dirty {
            return FrameDemand::Now;
        }
        FrameDemand::from_deadline(self.clock.next_wakeup(context))
    }

    /// One display-link tick: ready view tasks, due animations and the
    /// compositor clock, then layout. Returns whether the frame has anything
    /// new to present; on `false` the shell skips painting.
    pub fn prepare_frame(&mut self, now: Instant) -> Result<bool, FrameworkError> {
        let mut changed = std::mem::take(&mut self.needs_present);
        if nana_ui_runtime::view::poll_tasks() > 0 {
            changed = true;
        }
        let context = self.document.context();
        if self
            .clock
            .next_wakeup(context)
            .is_some_and(|deadline| deadline <= now)
        {
            let frame = self.clock.wake(self.document.context_mut(), now);
            changed |= frame.has_updates();
        }
        if self.document.compositor_needs_tick() {
            self.document
                .sync_presentation_clock(self.clock.runtime_time(now));
            changed = true;
        }
        changed |= self.flush()?;
        Ok(changed)
    }

    /// Route one touch sample, in physical px, preserving concurrent multi-touch
    /// `pointer_id` streams through `nana-ui-input`. Returns `false` for
    /// duplicate `Down` or `Move`/`Up`/`Cancel` of an unknown touch.
    pub fn push_touch(
        &mut self,
        phase: TouchPhase,
        physical_x: f32,
        physical_y: f32,
        pointer_id: u64,
    ) -> Result<bool, FrameworkError> {
        self.push_touch_at(phase, physical_x, physical_y, pointer_id, Instant::now())
    }

    /// [`Self::push_touch`] for a sample taken `at`, not when it arrives: a
    /// fling's velocity is measured from these times. Input is routed in time
    /// order: `at` must not precede the input before it, nor follow the input
    /// after it.
    pub fn push_touch_at(
        &mut self,
        phase: TouchPhase,
        physical_x: f32,
        physical_y: f32,
        pointer_id: u64,
        at: Instant,
    ) -> Result<bool, FrameworkError> {
        self.note_touch_activity(at);
        let (was_empty, is_primary) = match phase {
            TouchPhase::Down => {
                if self.active_touches.contains(&pointer_id) {
                    return Ok(false);
                }
                let empty = self.active_touches.is_empty();
                if empty {
                    self.primary_touch = Some(pointer_id);
                }
                self.active_touches.push(pointer_id);
                (empty, empty)
            }
            TouchPhase::Move => {
                if !self.active_touches.contains(&pointer_id) {
                    return Ok(false);
                }
                (false, self.primary_touch == Some(pointer_id))
            }
            TouchPhase::Up | TouchPhase::Cancel => {
                let Some(idx) = self.active_touches.iter().position(|&id| id == pointer_id) else {
                    return Ok(false);
                };
                self.active_touches.remove(idx);
                let is_primary = self.primary_touch == Some(pointer_id);
                if is_primary {
                    self.primary_touch = None;
                }
                (false, is_primary)
            }
        };
        let [x, y] = self.viewport.logical_point(physical_x, physical_y);
        if was_empty && !self.focused_editor_contains(x, y) {
            // A primary tap elsewhere commits the preedit while the editor still
            // has focus; the world drops a blurred node's composition.
            self.commit_ime_on_blur(at)?;
        }
        let (phase, buttons) = match phase {
            TouchPhase::Down => (PointerPhase::Down, 1),
            TouchPhase::Move => (PointerPhase::Move, 1),
            TouchPhase::Up => (PointerPhase::Up, 0),
            TouchPhase::Cancel => (PointerPhase::Cancel, 0),
        };
        self.dispatch_at(
            InputPayload::Pointer(PointerInput {
                phase,
                pointer_id: PointerId(pointer_id),
                pointer_type: PointerType::Touch,
                x,
                y,
                screen_x: x,
                screen_y: y,
                button: 0,
                buttons,
                pressure: 1.0,
                tangential_pressure: 0.0,
                tilt_x: 0,
                tilt_y: 0,
                twist: 0,
                is_primary,
                activation_click: false,
                click_count: u8::from(phase == PointerPhase::Down),
                modifiers: InputModifiers::default(),
            }),
            at,
        )?;
        self.sync_ime_lifecycle(at)?;
        Ok(true)
    }

    /// Route a hardware key, and the text it types after it.
    pub fn push_key(&mut self, key: KeyInput, text: Option<String>) -> Result<(), FrameworkError> {
        let sequence = self.route(InputPayload::Key(key))?;
        if let Some(text) = text {
            self.route(InputPayload::Text(CommittedText {
                text,
                key: Some(sequence),
            }))?;
        }
        self.flush()?;
        self.sync_ime_lifecycle(Instant::now())
    }

    /// Route a composition event from the native text proxy into the focused
    /// editor.
    pub fn push_composition(&mut self, event: CompositionInput) -> Result<(), FrameworkError> {
        if !self.ime_enabled {
            return Ok(());
        }
        self.dispatch(InputPayload::Composition(event))?;
        self.sync_ime_lifecycle(Instant::now())
    }

    /// The focused editor, for the native text proxy.
    pub fn text_input(&self) -> Option<TextInputSnapshot> {
        let document = self.document.document();
        let (target, state) = self.document.context().focused_text_input(document)?;
        if !self
            .document
            .context()
            .world()
            .accessibility(target)
            .is_some_and(|node| node.editable)
        {
            return None;
        }
        let session = state.session();
        let Some(composition) = session.composition() else {
            return Some(TextInputSnapshot {
                text: state.value.to_owned(),
                selection: (state.selection.anchor, state.selection.focus),
                marked: None,
            });
        };
        let marked = composition.display_range();
        let selection = match &composition.selection {
            Some(selection) => (marked.start + selection.start, marked.start + selection.end),
            None => (marked.end, marked.end),
        };
        Some(TextInputSnapshot {
            text: session.display_text().into_owned(),
            selection,
            marked: Some((marked.start, marked.end)),
        })
    }

    /// The native text system moved the selection (selection handles, a tap
    /// in the text): byte offsets into [`TextInputSnapshot::text`].
    pub fn set_text_selection(
        &mut self,
        anchor: usize,
        focus: usize,
    ) -> Result<(), FrameworkError> {
        let document = self.document.document();
        let Some((target, _)) = self.document.context().focused_text_input(document) else {
            return Ok(());
        };
        self.apply_accessibility_action(AccessibilityActionRequest {
            target,
            action: AccessibilityAction::SetSelection(TextSelection::new(anchor, focus)),
        })
        .map(drop)
    }

    /// The focused editor's box in logical px: where the shell places its
    /// native text proxy so the platform's text gestures land on it.
    pub fn text_input_bounds(&self) -> Option<LogicalRect> {
        let document = self.document.document();
        let context = self.document.context();
        let (target, _) = context.focused_text_input(document)?;
        let layout = context.world().layout_box(target)?;
        Some(LogicalRect::new(
            layout.x,
            layout.y,
            layout.width,
            layout.height,
        ))
    }

    /// The byte offset a logical point lands on in the focused editor: the
    /// native text system's `closestPosition(to:)`.
    pub fn text_offset_at(&mut self, x: f32, y: f32) -> Option<usize> {
        let document = self.document.document();
        self.document
            .context()
            .focused_text_offset_at(document, x, y, &mut self.shaper)
            .ok()
            .flatten()
    }

    /// The caret box before byte `offset` of the focused editor, in logical
    /// px: the native text system's `caretRect(for:)`, and the ends of its
    /// selection rects.
    pub fn text_caret_rect(&mut self, offset: usize) -> Option<LogicalRect> {
        let document = self.document.document();
        let caret = self
            .document
            .context()
            .focused_text_caret_rect(document, offset, &mut self.shaper)
            .ok()
            .flatten()?;
        Some(LogicalRect::new(
            caret.x,
            caret.y,
            caret.width,
            caret.height,
        ))
    }

    pub fn accessibility_enabled(&self) -> bool {
        self.document.accessibility_enabled()
    }

    pub fn set_accessibility_enabled(&mut self, enabled: bool) {
        self.document.set_accessibility_enabled(enabled);
        if !enabled {
            self.pending_accessibility.clear();
            self.pending_accessibility_overflow = false;
        }
    }

    /// Full semantic tree snapshot for initial platform accessibility
    /// activation or resynchronization.
    pub fn accessibility_snapshot(&self) -> AccessibilityUpdate {
        AccessibilityUpdate::Full {
            generation: Some(self.document.context().world().generation()),
            nodes: self.accessibility_nodes(),
        }
    }

    /// Drain accessibility updates buffered across flushes since the last call.
    pub fn take_accessibility_updates(&mut self) -> Vec<AccessibilityUpdate> {
        if !self.document.accessibility_enabled() {
            self.pending_accessibility.clear();
            self.pending_accessibility_overflow = false;
            return Vec::new();
        }
        if self.pending_accessibility_overflow {
            self.pending_accessibility.clear();
            self.pending_accessibility_overflow = false;
            return vec![self.accessibility_snapshot()];
        }
        std::mem::take(&mut self.pending_accessibility)
    }

    fn record_accessibility_delta(&mut self, delta: AccessibilityDelta) {
        if delta.updated.is_empty() && delta.removed.is_empty() {
            return;
        }
        if self.pending_accessibility_overflow {
            return;
        }
        if self.pending_accessibility.len() >= MAX_PENDING_ACCESSIBILITY_UPDATES {
            self.pending_accessibility.clear();
            self.pending_accessibility_overflow = true;
            return;
        }
        self.pending_accessibility
            .push(AccessibilityUpdate::Delta(delta));
    }

    /// Accessibility nodes the shell publishes to TalkBack through
    /// AccessKit: each node's `bounds` and `transform` are relative to its
    /// parent's space ([`AccessibilityNode::to_parent`]).
    pub fn accessibility_nodes(&self) -> Vec<AccessibilityNode> {
        self.document
            .context()
            .world()
            .project_accessibility(self.document.document())
    }

    /// [`Self::accessibility_nodes`] with every node's `bounds` the box
    /// around it in the surface's logical px and no `transform`: for a shell
    /// that hands VoiceOver a flat list of frames.
    pub fn accessibility_nodes_in_viewport(&self) -> Vec<AccessibilityNode> {
        self.document
            .context()
            .world()
            .project_accessibility_in_viewport(self.document.document())
    }

    pub fn apply_accessibility_action(
        &mut self,
        request: AccessibilityActionRequest,
    ) -> Result<bool, FrameworkError> {
        let document = self.document.document();
        let applied = self
            .document
            .context_mut()
            .apply_accessibility_action(document, request)?;
        self.flush()?;
        self.sync_ime_lifecycle(Instant::now())?;
        Ok(applied)
    }

    /// Layout the document at the current viewport. Returns whether it did
    /// any work.
    fn flush(&mut self) -> Result<bool, FrameworkError> {
        self.apply_appearance()?;
        let (width, height) = self.viewport.logical_size();
        let context = self.document.context_mut();
        context.set_media_viewport(width, height);
        let pending_fonts = context.take_pending_font_faces();
        if !pending_fonts.is_empty() {
            let _ = nana_ui_renderer::ingest_font_face_rules(&pending_fonts);
        }
        let update = self
            .document
            .flush(LayoutViewport::new(width, height), &mut self.shaper)?;
        let changed = !update.is_idle();
        self.needs_present |= changed;
        if self.document.accessibility_enabled() {
            self.record_accessibility_delta(update.accessibility);
        }
        Ok(changed)
    }

    fn apply_appearance(&mut self) -> Result<(), FrameworkError> {
        let theme = theme_appearance(self.appearance);
        let wanted = (
            theme,
            self.appearance.text_scale,
            self.appearance.reduced_motion,
        );
        if self.applied == Some(wanted) {
            return Ok(());
        }
        let document = self.document.document();
        let compiled = self.compiled(theme)?;
        let context = self.document.context_mut();
        context.set_theme_tokens(compiled)?;
        context.set_document_text_scale(document, Some(wanted.1));
        context.set_system_reduced_motion(wanted.2);
        self.applied = Some(wanted);
        Ok(())
    }

    /// Pad the root by the safe area so the application's view fills what
    /// the system leaves uncovered; the root's background still covers the
    /// whole surface.
    fn pad_root(&mut self) -> Result<(), FrameworkError> {
        let safe = self.viewport.logical_safe_area();
        self.document
            .context_mut()
            .update_component(self.root, move |root, _| {
                let layout = Arc::make_mut(&mut root.style.layout);
                layout.padding_top = Some(LengthSpec::Px(safe.top));
                layout.padding_right = Some(LengthSpec::Px(safe.right));
                layout.padding_bottom = Some(LengthSpec::Px(safe.bottom));
                layout.padding_left = Some(LengthSpec::Px(safe.left));
            })
    }

    fn route(&mut self, payload: InputPayload) -> Result<InputSequence, FrameworkError> {
        self.route_at(payload, Instant::now())
    }

    fn route_at(
        &mut self,
        payload: InputPayload,
        at: Instant,
    ) -> Result<InputSequence, FrameworkError> {
        let now = self.clock.runtime_time(at);
        let event = CanonicalInputEvent {
            metadata: self.sequencer.stamp(DeviceId(0), now),
            payload,
        };
        let sequence = event.metadata.sequence;
        match self.document.context_mut().route_input(
            &event,
            &mut self.services,
            Some(&mut self.shaper),
        ) {
            Ok(_) => Ok(sequence),
            Err(InputRouteError::Dispatch(error)) => Err(error),
            // One source, bound once, stamped in order: a rejection is a host
            // bug, reported as invalid input.
            Err(_) => Err(FrameworkError::InvalidInput),
        }
    }

    fn dispatch(&mut self, payload: InputPayload) -> Result<(), FrameworkError> {
        self.dispatch_at(payload, Instant::now())
    }

    fn dispatch_at(&mut self, payload: InputPayload, at: Instant) -> Result<(), FrameworkError> {
        self.route_at(payload, at)?;
        self.flush().map(drop)
    }

    fn editor_focused(&self) -> bool {
        self.text_input().is_some()
    }

    fn focused_editor_contains(&self, x: f32, y: f32) -> bool {
        let document = self.document.document();
        let context = self.document.context();
        let Some((target, _)) = context.focused_text_input(document) else {
            return false;
        };
        context.world().layout_box(target).is_some_and(|layout| {
            x >= layout.x
                && x < layout.x + layout.width
                && y >= layout.y
                && y < layout.y + layout.height
        })
    }

    fn sync_ime_lifecycle(&mut self, at: Instant) -> Result<(), FrameworkError> {
        let focused = self.editor_focused();
        if focused && !self.ime_enabled {
            self.ime_enabled = true;
            self.dispatch_at(InputPayload::Composition(CompositionInput::Enabled), at)?;
        } else if !focused && self.ime_enabled {
            self.ime_enabled = false;
        }
        Ok(())
    }

    fn commit_ime_on_blur(&mut self, at: Instant) -> Result<(), FrameworkError> {
        let enabled = std::mem::replace(&mut self.ime_enabled, false);
        if !enabled || !self.editor_focused() {
            return Ok(());
        }
        self.dispatch_at(InputPayload::Composition(CompositionInput::Disabled), at)
    }
}

fn theme_appearance(appearance: MobileAppearance) -> ThemeAppearance {
    if appearance.dark {
        ThemeAppearance::Dark
    } else {
        ThemeAppearance::Light
    }
}

/// The built-in light or dark theme at [`TOUCH_METRICS`] density, compiled
/// once per mode.
fn touch_theme(mode: ThemeAppearance) -> Result<Arc<CompiledTheme>, FrameworkError> {
    static LIGHT: OnceLock<Arc<CompiledTheme>> = OnceLock::new();
    static DARK: OnceLock<Arc<CompiledTheme>> = OnceLock::new();
    let (slot, definition) = match mode {
        ThemeAppearance::Light => (&LIGHT, ThemeDefinition::NANA_LIGHT),
        _ => (&DARK, ThemeDefinition::NANA_DARK),
    };
    if let Some(theme) = slot.get() {
        return Ok(Arc::clone(theme));
    }
    let compiled = definition
        .with_metrics(TOUCH_METRICS)
        .compile()
        .map_err(|_| FrameworkError::InvalidInput)?;
    Ok(Arc::clone(slot.get_or_init(|| Arc::new(compiled))))
}

fn root_host() -> List {
    let mut list = List::new();
    list.style
        .set_background(Some(SemanticColorRole::Background));
    let layout = Arc::make_mut(&mut list.style.layout);
    layout.direction = Some(FlexDirection::Column);
    layout.width = Some(LengthSpec::Fill);
    layout.height = Some(LengthSpec::Fill);
    list
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod accessibility_tests {
    use std::sync::{Arc, Mutex};

    use nana_ui_platform::{
        SharedClipboardHost, TextInputContext, UnsupportedClipboard, shared_clipboard,
    };
    use nana_ui_runtime::view::{entity_ref, widget, with_refs};
    use nana_ui_runtime::{Activate, Button, List};

    use super::*;
    use crate::viewport::SafeArea;

    struct NoopPlatform;

    impl MobilePlatform for NoopPlatform {
        fn set_text_input(&mut self, _state: Option<&TextInputContext>) {}

        fn clipboard(&self) -> SharedClipboardHost {
            shared_clipboard(UnsupportedClipboard)
        }
    }

    #[test]
    fn accessibility_gating_drops_nothing_while_enabled_and_stays_quiet_when_disabled() {
        let viewport = MobileViewport::new((1080, 1920), 2.0, SafeArea::default());
        let mut runtime = MobileRuntime::new(
            viewport,
            MobileAppearance::default(),
            Box::new(NoopPlatform),
        )
        .expect("mobile runtime");

        runtime.set_accessibility_enabled(false);
        assert!(!runtime.accessibility_enabled());
        assert!(runtime.take_accessibility_updates().is_empty());

        let clicks = Arc::new(Mutex::new(0u32));
        let clicks_cb = Arc::clone(&clicks);
        let (_, button) = runtime
            .mount(move || {
                let button = entity_ref();
                with_refs(
                    widget(List::new()).key("page").children(
                        widget(Button::new("Tap")).key("btn").entity_ref(button).on(
                            move |_: &Activate| {
                                *clicks_cb.lock().unwrap() += 1;
                            },
                        ),
                    ),
                    button,
                )
            })
            .expect("mount");
        assert!(
            runtime.take_accessibility_updates().is_empty(),
            "disabled runtime must not buffer updates"
        );

        runtime.set_accessibility_enabled(true);
        assert!(runtime.accessibility_enabled());
        let AccessibilityUpdate::Full { generation, nodes } = runtime.accessibility_snapshot()
        else {
            panic!("expected full snapshot on activation");
        };
        assert!(generation.is_some());
        assert!(!nodes.is_empty());

        // Intermediate flushes (touch + accessibility action) buffer deltas in order.
        let layout = runtime
            .document()
            .context()
            .world()
            .layout_box(button.stable_id())
            .expect("button layout");
        let scale = runtime.viewport().scale;
        let x = (layout.x + layout.width * 0.5) * scale;
        let y = (layout.y + layout.height * 0.5) * scale;
        assert!(runtime.push_touch(TouchPhase::Down, x, y, 1).unwrap());
        assert!(runtime.push_touch(TouchPhase::Up, x, y, 1).unwrap());
        assert_eq!(*clicks.lock().unwrap(), 1);
        assert!(
            runtime
                .apply_accessibility_action(AccessibilityActionRequest {
                    target: button.stable_id(),
                    action: AccessibilityAction::Click,
                })
                .unwrap()
        );
        assert_eq!(*clicks.lock().unwrap(), 2);
        runtime
            .document
            .context_mut()
            .update_component(button, |btn, _| {
                btn.label = "Updated".into();
            })
            .unwrap();
        runtime.prepare_frame(Instant::now()).unwrap();
        let updates = runtime.take_accessibility_updates();
        assert!(
            !updates.is_empty(),
            "intermediate flushes must preserve deltas"
        );
        assert!(
            updates
                .iter()
                .all(|update| matches!(update, AccessibilityUpdate::Delta(_)))
        );
        assert!(runtime.take_accessibility_updates().is_empty());

        // Disabling clears any buffered deltas.
        runtime
            .document
            .context_mut()
            .update_component(button, |btn, _| {
                btn.label = "Changed".into();
            })
            .unwrap();
        runtime.prepare_frame(Instant::now()).unwrap();
        runtime.set_accessibility_enabled(false);
        assert!(runtime.take_accessibility_updates().is_empty());
    }

    #[test]
    fn buffered_accessibility_deltas_coalesce_to_full_when_over_budget() {
        let viewport = MobileViewport::new((1080, 1920), 2.0, SafeArea::default());
        let mut runtime = MobileRuntime::new(
            viewport,
            MobileAppearance::default(),
            Box::new(NoopPlatform),
        )
        .expect("mobile runtime");
        let (_, button) = runtime
            .mount(|| {
                let button = entity_ref();
                with_refs(
                    widget(Button::new("0")).key("btn").entity_ref(button),
                    button,
                )
            })
            .expect("mount");
        let _ = runtime.take_accessibility_updates();

        for i in 1..=(MAX_PENDING_ACCESSIBILITY_UPDATES + 5) {
            runtime
                .document
                .context_mut()
                .update_component(button, move |btn, _| {
                    btn.label = format!("Label {i}").into();
                })
                .unwrap();
            runtime.prepare_frame(Instant::now()).unwrap();
        }
        assert!(runtime.pending_accessibility.is_empty());
        assert!(runtime.pending_accessibility_overflow);
        let drained = runtime.take_accessibility_updates();
        assert_eq!(drained.len(), 1);
        assert!(matches!(drained[0], AccessibilityUpdate::Full { .. }));
        assert!(!runtime.pending_accessibility_overflow);
    }
}
