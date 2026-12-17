//! L3 Runtime agent session.

use std::path::{Path, PathBuf};
use std::time::Duration;

use nana_ui_core::{
    SemanticColorRole, ThemeAppearance, ThemeCategoryGenerations, ThemePackageProvenance,
    ThemeRecipeFamily, ThemeRegistry,
};
use nana_ui_headless::{NanaTextShaper, RuntimeDocument, RuntimeFrameUpdate};
use nana_ui_platform::{
    FileDragInput, FileDragKind, InputModifiers, InputPayload, KeyInput, KeyState, LogicalKey,
    PhysicalKey, PointerInput, PointerPhase, WheelInput, WheelUnit,
};
use nana_ui_renderer::{HostTextureRegistry, SceneGpuRendererRegistry};
use nana_ui_runtime::{
    AccessibilityAction, AccessibilityActionRequest, HeadlessInput, InputCounters,
    LastThemeInvalidation, LayoutViewport, StableNodeId, ThemeDependencySummary,
    ThemeInvalidationTrigger,
};
use std::borrow::Cow;
use std::sync::Arc;

use super::protocol::{
    HitDump, KeyStroke, PixelStats, PointerGesture, SceneProbeDump, SessionInfo,
    ThemeCategoryCountDump, ThemeCategoryGenerationsDump, ThemeColorOverrideDump,
    ThemeDependencySummaryDump, ThemeInspectDump, ThemeInteractionStateDump, ThemeInvalidationDump,
    ThemeName, ThemeNodeInvalidationStatusDump, ThemeOverrideDump, ThemePackageLayerDump,
    ThemePackageLoadDump, ThemePackageProvenanceDump, ThemeResolvedTokenDump, ThemeScopeLayerDump,
    ThemeTraceLayerDump, ThemeTransitionSourceDump,
};
use super::session::AgentSession;
use super::{AccessibilityDumpNode, AgentError, scene_probe};
use crate::offscreen::{self, OffscreenSnapshots, Size};

/// L3 Runtime document driven without a winit window.
pub struct RuntimeAgentSession {
    document: RuntimeDocument,
    shaper: NanaTextShaper,
    gpu: Option<OffscreenSnapshots>,
    gpu_renderers: Option<SceneGpuRendererRegistry>,
    scale_factor: f32,
    width: u32,
    height: u32,
    /// `None` follows the document's active theme. A fixed light clear made
    /// every dark-theme screenshot lie about its background.
    clear: Option<[f32; 4]>,
    host_textures: HostTextureRegistry,
    /// The session's input source: the same routing a native window's input
    /// takes, bound to this document, with a headless host behind it.
    ///
    /// Its clock moves one frame per dispatched event. A zero timestamp would
    /// silently disable every time-gated path in the Runtime (tooltip delay,
    /// the split handle hover probe); a fixed step rather than the wall clock
    /// keeps a scripted session reproducible.
    input: HeadlessInput,
    theme_registry: ThemeRegistry,
}

/// One frame at 60Hz. What the input clock advances per dispatched event.
const INPUT_FRAME: Duration = Duration::from_millis(16);

impl RuntimeAgentSession {
    pub fn new(document: RuntimeDocument, width: u32, height: u32) -> Result<Self, AgentError> {
        Self::new_scaled(document, width, height, 1.0)
    }

    /// Width and height are logical pixels; PNG dimensions include the scale.
    pub fn new_scaled(
        document: RuntimeDocument,
        width: u32,
        height: u32,
        scale_factor: f32,
    ) -> Result<Self, AgentError> {
        if !scale_factor.is_finite() || scale_factor <= 0.0 {
            return Err(AgentError(
                "snapshot scale must be finite and positive".into(),
            ));
        }
        let document_id = document.document();
        let mut document = document;
        crate::register_document_capabilities(document.context_mut());
        let input = HeadlessInput::bind(document.context_mut(), document_id);
        let mut session = Self {
            scale_factor,
            document,
            shaper: NanaTextShaper::default(),
            gpu: None,
            gpu_renderers: None,
            width,
            height,
            clear: None,
            host_textures: HostTextureRegistry::new(),
            input,
            theme_registry: ThemeRegistry::default(),
        };
        session.flush()?;
        Ok(session)
    }

    /// Host textures sampled by `nana.host-texture` nodes during a screenshot.
    /// Without a registry every Avatar, Thumbnail and video node paints its
    /// placeholder, which is indistinguishable from a binding that never landed.
    pub fn host_textures(&self) -> &HostTextureRegistry {
        &self.host_textures
    }

    /// Background actually used for the next screenshot.
    pub fn clear_color(&self) -> [f32; 4] {
        self.clear.unwrap_or_else(|| {
            let color = self
                .document
                .context()
                .world()
                .style_model()
                .color(SemanticColorRole::Background);
            [color.r, color.g, color.b, color.a]
        })
    }

    pub fn document(&self) -> &RuntimeDocument {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut RuntimeDocument {
        &mut self.document
    }

    /// Input routing counters for adapter conformance and performance
    /// fixtures. Reading them does not schedule a frame or walk the document.
    pub fn input_counters(&self) -> InputCounters {
        self.document.context().input_counters()
    }

    /// Route one event at the next input frame.
    fn dispatch_input(&mut self, payload: InputPayload) -> Result<(), AgentError> {
        self.input.advance(INPUT_FRAME);
        self.input
            .route_shaped(self.document.context_mut(), payload, Some(&mut self.shaper))
            .map(|_| ())
            .map_err(|error| AgentError(error.to_string()))
    }

    fn dispatch_pointer(
        &mut self,
        phase: PointerPhase,
        x: f32,
        y: f32,
        button: i16,
        buttons: u16,
    ) -> Result<(), AgentError> {
        self.dispatch_input(InputPayload::Pointer(PointerInput {
            button,
            buttons,
            pressure: 0.5,
            ..PointerInput::mouse(phase, x, y)
        }))
    }

    /// Deliver one headless pointer sample through the canonical input
    /// lowering and router. This is the reference adapter entry point for
    /// fixtures that need a precise drag rather than a click helper.
    pub fn pointer_event(
        &mut self,
        phase: PointerPhase,
        x: f32,
        y: f32,
        button: i16,
        buttons: u16,
    ) -> Result<(), AgentError> {
        self.dispatch_pointer(phase, x, y, button, buttons)
    }

    /// Drains one frame. Work counters survive idle frames; per-frame
    /// accounting counts only a flush that is not [`RuntimeFrameUpdate::is_idle`].
    pub fn flush(&mut self) -> Result<RuntimeFrameUpdate, AgentError> {
        self.document
            .flush(
                LayoutViewport::new(self.width as f32, self.height as f32),
                &mut self.shaper,
            )
            .map_err(|error| AgentError(error.to_string()))
    }

    pub fn accessibility_dump(&self) -> Vec<AccessibilityDumpNode> {
        super::accessibility_dump(&self.document)
    }

    pub fn click_xy(&mut self, x: f32, y: f32) -> Result<bool, AgentError> {
        self.dispatch_pointer(PointerPhase::Down, x, y, 0, button_mask(0))?;
        self.dispatch_pointer(PointerPhase::Up, x, y, 0, 0)?;
        self.flush()?;
        Ok(true)
    }

    /// Secondary-button click (button 2), the way a right-click reaches the
    /// tree. Context menus open on the press, so both phases are sent with the
    /// button held then released — a primary [`Self::click_xy`] never routes
    /// there, and hand-rolling the pointer events is the same boilerplate in
    /// every consumer that wants to verify a context menu headlessly.
    pub fn secondary_click_xy(&mut self, x: f32, y: f32) -> Result<bool, AgentError> {
        self.dispatch_pointer(PointerPhase::Down, x, y, 2, button_mask(2))?;
        self.dispatch_pointer(PointerPhase::Up, x, y, 2, 0)?;
        self.flush()?;
        Ok(true)
    }

    pub fn click_node(&mut self, id: u64) -> Result<bool, AgentError> {
        let target =
            StableNodeId::new(id).ok_or_else(|| AgentError("node id 0 is reserved".into()))?;
        let document_id = self.document.document();
        let handled = self
            .document
            .context_mut()
            .apply_accessibility_action(
                document_id,
                AccessibilityActionRequest {
                    target,
                    action: AccessibilityAction::Click,
                },
            )
            .map_err(|error| AgentError(error.to_string()))?;
        self.flush()?;
        Ok(handled)
    }

    pub fn type_text(&mut self, text: &str) -> Result<(), AgentError> {
        for character in text.chars() {
            let key = character.to_string();
            self.input.advance(INPUT_FRAME);
            self.input
                .press(
                    self.document.context_mut(),
                    KeyInput {
                        physical: PhysicalKey(Cow::Borrowed("Unidentified")),
                        logical: LogicalKey(Cow::Owned(key.clone())),
                        state: KeyState::Pressed,
                        repeat: false,
                        modifiers: InputModifiers::default(),
                    },
                    Some(&key),
                    Some(&mut self.shaper),
                )
                .map_err(|error| AgentError(error.to_string()))?;
        }
        self.flush()?;
        Ok(())
    }

    /// Wheel-scroll at a point, in logical pixels. Positive `delta_y` scrolls
    /// content up (the same sign the platform reports). Retained scroll,
    /// nested-clip hit testing and virtual materialisation only misbehave once
    /// something has actually scrolled, so a headless session that cannot
    /// scroll cannot reproduce that whole class of defect.
    pub fn scroll_by(
        &mut self,
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
    ) -> Result<(), AgentError> {
        self.dispatch_input(InputPayload::Wheel(WheelInput {
            pointer_id: nana_ui_platform::PointerId(1),
            x,
            y,
            delta_x,
            delta_y,
            unit: WheelUnit::Pixels,
            modifiers: InputModifiers::default(),
        }))?;
        self.flush()?;
        Ok(())
    }

    /// Move the pointer without pressing, so hover-only presentation (tooltips,
    /// hover cards, row affordances) can be captured.
    pub fn hover_xy(&mut self, x: f32, y: f32) -> Result<(), AgentError> {
        self.dispatch_pointer(PointerPhase::Move, x, y, 0, 0)?;
        self.flush()?;
        Ok(())
    }

    /// One phase of a file drag from outside the window (#352): `Hover` over
    /// `(x, y)`, `Drop` there, or `Cancel` (the drag left the window). It
    /// takes the route a native window's file drag does, so drop targets
    /// hear the same [`nana_ui_runtime::FileDropEvent`]s.
    pub fn file_drag_xy(
        &mut self,
        kind: FileDragKind,
        paths: &[PathBuf],
        x: f32,
        y: f32,
    ) -> Result<(), AgentError> {
        self.dispatch_input(InputPayload::FileDrag(FileDragInput {
            kind,
            paths: paths.to_vec(),
            position: (kind != FileDragKind::Cancel).then_some((x, y)),
            modifiers: InputModifiers::default(),
        }))?;
        self.flush()?;
        Ok(())
    }

    /// Drag `paths` in over `(x, y)` and drop them there.
    pub fn drop_files_xy(&mut self, paths: &[PathBuf], x: f32, y: f32) -> Result<(), AgentError> {
        self.file_drag_xy(FileDragKind::Hover, paths, x, y)?;
        self.file_drag_xy(FileDragKind::Drop, paths, x, y)
    }

    /// Press and release one named key. `key` and `code` follow the platform
    /// input contract (`"Escape"`, `"ArrowDown"`, `"Enter"`, …); no text is
    /// committed, which is what separates navigation from [`Self::type_text`].
    pub fn key_press(
        &mut self,
        key: &str,
        code: &str,
        modifiers: InputModifiers,
    ) -> Result<(), AgentError> {
        for state in [KeyState::Pressed, KeyState::Released] {
            self.dispatch_input(InputPayload::Key(KeyInput {
                physical: PhysicalKey(Cow::Owned(code.to_owned())),
                logical: LogicalKey(Cow::Owned(key.to_owned())),
                state,
                repeat: false,
                modifiers,
            }))?;
        }
        self.flush()?;
        Ok(())
    }

    /// Use the consumer's real GPU nodes in its offscreen evidence.
    pub fn set_gpu_renderers(&mut self, renderers: SceneGpuRendererRegistry) {
        self.gpu_renderers = Some(renderers);
    }

    pub fn screenshot_rgba(&mut self) -> Result<(Size<u32>, Vec<u8>), AgentError> {
        self.flush()?;
        let size = Size::new(
            (self.width as f32 * self.scale_factor).round() as u32,
            (self.height as f32 * self.scale_factor).round() as u32,
        );
        let scale = self.scale_factor;
        let clear = self.clear_color();
        let scene = self.document.scene().clone();
        let textures = self.host_textures.clone();
        let custom = self.gpu_renderers.clone();
        let gpu = self.gpu_mut()?;
        let renderers = custom.unwrap_or_else(|| gpu.default_gpu_renderers());
        let pixels = gpu
            .paint_layers_scaled(
                &[(&scene, true)],
                size,
                scale,
                clear,
                Some(&textures),
                Some(&renderers),
            )
            .map_err(|error| AgentError(error.to_string()))?;
        Ok((size, pixels))
    }

    /// Returns the frame's own verdict, so a caller never has to decide by eye
    /// whether anything painted.
    pub fn screenshot_png(&mut self, path: impl AsRef<Path>) -> Result<PixelStats, AgentError> {
        let clear = self.clear_color();
        let (size, pixels) = self.screenshot_rgba()?;
        offscreen::write_painter_png(path.as_ref(), size, &pixels)
            .map_err(|error| AgentError(error.to_string()))?;
        Ok(super::pixels::pixel_stats(size, &pixels, clear))
    }

    fn gpu_mut(&mut self) -> Result<&mut OffscreenSnapshots, AgentError> {
        if self.gpu.is_none() {
            self.gpu =
                Some(OffscreenSnapshots::new().map_err(|error| AgentError(error.to_string()))?);
        }
        Ok(self.gpu.as_mut().expect("gpu initialized"))
    }
}

impl AgentSession for RuntimeAgentSession {
    fn describe(&self) -> SessionInfo {
        SessionInfo {
            kind: "runtime".into(),
            width: self.width,
            height: self.height,
            scale: self.scale_factor,
            clear: self.clear_color(),
        }
    }

    fn flush(&mut self) -> Result<(), AgentError> {
        Self::flush(self).map(drop)
    }

    fn accessibility_nodes(&self) -> Vec<AccessibilityDumpNode> {
        self.accessibility_dump()
    }

    fn set_viewport(&mut self, width: u32, height: u32, scale: f32) -> Result<(), AgentError> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(AgentError("scale must be finite and positive".into()));
        }
        if width == 0 || height == 0 {
            return Err(AgentError("viewport must be non-zero".into()));
        }
        self.width = width;
        self.height = height;
        self.scale_factor = scale;
        Self::flush(self).map(drop)
    }

    fn set_theme(&mut self, mode: ThemeName) -> Result<(), AgentError> {
        let mode = match mode {
            ThemeName::Light => ThemeAppearance::Light,
            ThemeName::Dark => ThemeAppearance::Dark,
        };
        self.document
            .context_mut()
            .set_preset_theme(mode)
            .map_err(|error| AgentError(error.to_string()))?;
        Self::flush(self).map(drop)
    }

    fn set_clear(&mut self, clear: Option<[f32; 4]>) {
        self.clear = clear;
    }

    fn pointer(&mut self, gesture: PointerGesture) -> Result<bool, AgentError> {
        match gesture {
            PointerGesture::Click { x, y, button: 0 } => self.click_xy(x, y),
            PointerGesture::Click { x, y, .. } => self.secondary_click_xy(x, y),
            PointerGesture::Hover { x, y } => self.hover_xy(x, y).map(|()| true),
            PointerGesture::Scroll {
                x,
                y,
                delta_x,
                delta_y,
            } => self.scroll_by(x, y, delta_x, delta_y).map(|()| true),
        }
    }

    fn activate(&mut self, node: u64) -> Result<bool, AgentError> {
        self.click_node(node)
    }

    fn keyboard(&mut self, stroke: KeyStroke) -> Result<(), AgentError> {
        self.key_press(&stroke.key, &stroke.code, modifiers(&stroke))
    }

    fn type_text(&mut self, text: &str) -> Result<(), AgentError> {
        Self::type_text(self, text)
    }

    fn inspect(&self, node: u64) -> Result<super::protocol::InspectDump, AgentError> {
        document_inspect(&self.document, node)
    }

    fn set_field(&mut self, node: u64, field: &str, value: &str) -> Result<(), AgentError> {
        document_set_field(&mut self.document, node, field, value)?;
        Self::flush(self).map(drop)
    }

    fn theme_inspect(&self, node: u64) -> Result<ThemeInspectDump, AgentError> {
        document_theme_inspect(&self.document, node, Some(&self.theme_registry))
    }

    fn theme_invalidation(&self) -> Result<Option<ThemeInvalidationDump>, AgentError> {
        Ok(document_theme_invalidation(&self.document))
    }

    fn load_theme_package(
        &mut self,
        json: &str,
        apply: bool,
    ) -> Result<ThemePackageLoadDump, AgentError> {
        let loaded =
            document_load_theme_package(&mut self.document, &mut self.theme_registry, json, apply)?;
        if apply {
            Self::flush(self)?;
        }
        Ok(loaded)
    }

    fn set_value(&mut self, node: u64, value: &str) -> Result<bool, AgentError> {
        let target =
            StableNodeId::new(node).ok_or_else(|| AgentError("node id 0 is reserved".into()))?;
        let document_id = self.document.document();
        let handled = self
            .document
            .context_mut()
            .apply_accessibility_action(
                document_id,
                AccessibilityActionRequest {
                    target,
                    action: AccessibilityAction::SetValue(value.to_owned()),
                },
            )
            .map_err(|error| AgentError(error.to_string()))?;
        Self::flush(self)?;
        Ok(handled)
    }

    fn hit_test(&self, x: f32, y: f32) -> Vec<HitDump> {
        document_hit_test(&self.document, x, y)
    }

    fn scene_probe(&self, node: u64) -> Option<SceneProbeDump> {
        document_scene_probe(
            &self.document,
            (self.width as f32, self.height as f32),
            node,
        )
    }

    fn screenshot_rgba(&mut self) -> Result<(Size<u32>, Vec<u8>), AgentError> {
        Self::screenshot_rgba(self)
    }

    fn resolve_agent_id(&self, agent_id: &str) -> Option<u64> {
        self.accessibility_dump()
            .into_iter()
            .find(|node| node.agent_id.as_deref() == Some(agent_id))
            .map(|node| node.id)
    }
}

/// Inspect a retained node inside `document`.
pub fn document_inspect(
    document: &RuntimeDocument,
    node: u64,
) -> Result<super::protocol::InspectDump, AgentError> {
    use super::protocol::{
        AppliedDump, CauseDump, DynamicDump, FieldDump, InspectDump, LayoutCauseDump,
        LayoutNodeDump, SegmentDump,
    };
    let target =
        StableNodeId::new(node).ok_or_else(|| AgentError("node id 0 is reserved".into()))?;
    let context = document.context();
    let inspection = context
        .inspect(target)
        .ok_or_else(|| AgentError(format!("node {node} does not exist")))?;
    #[cfg(feature = "reactive-trace")]
    let causes = context
        .why_updated(target)
        .map(|why| {
            why.causes
                .iter()
                .map(|cause| CauseDump {
                    written_at: cause.written_at.to_string(),
                    signal_created: cause.signal_created.map(|at| at.to_string()),
                })
                .collect()
        })
        .unwrap_or_default();
    #[cfg(not(feature = "reactive-trace"))]
    let causes: Vec<CauseDump> = Vec::new();
    Ok(InspectDump {
        control: inspection.control.map(str::to_owned),
        element: inspection
            .source_element
            .map(|at| at.to_string())
            .or_else(|| inspection.element.map(|at| at.to_string())),
        fields: inspection
            .fields
            .into_iter()
            .map(|field| FieldDump {
                name: field.name.to_owned(),
                value: field.value,
                bound_at: field
                    .source_bound_at
                    .map(|at| at.to_string())
                    .or_else(|| field.bound_at.map(|at| at.to_string())),
            })
            .collect(),
        causes,
        layout: inspection.layout.map(|cause| {
            let invalidation = cause.invalidation;
            LayoutCauseDump {
                pending: cause.pending,
                seed: cause.seed,
                source: format!("{:?}", invalidation.source).to_ascii_lowercase(),
                reasons: invalidation.reason.names().map(str::to_owned).collect(),
                stages: invalidation.kind.names().map(str::to_owned).collect(),
                changed: invalidation
                    .changed_inputs
                    .names()
                    .map(str::to_owned)
                    .collect(),
                dependencies: invalidation
                    .affected_axes
                    .names()
                    .map(str::to_owned)
                    .collect(),
            }
        }),
        dynamic: inspection.dynamic.map(|dynamic| DynamicDump {
            generation: dynamic.generation,
            segments: dynamic
                .segments
                .iter()
                .map(|segment| SegmentDump {
                    capacity: segment.capacity.0,
                    cost: segment.marginal_cost.finite(),
                    kind: format!("{:?}", segment.kind).to_ascii_lowercase(),
                    class: format!("{:?}", segment.execution_class).to_ascii_lowercase(),
                    sources: segment.sources,
                })
                .collect(),
            applied: dynamic.applied.map(|applied| AppliedDump {
                axis: if applied.inline { "inline" } else { "block" }.to_owned(),
                amount: applied.amount.0,
                padding: applied.padding.0,
            }),
        }),
        layout_node: inspection.layout_node.map(|layout| {
            let view = layout.view;
            let lower = |value: &dyn std::fmt::Debug| format!("{value:?}").to_ascii_lowercase();
            LayoutNodeDump {
                node: view.id.get(),
                intent: format!(
                    "display={} direction={} position={}",
                    view.intent.display.map_or("auto".into(), |d| lower(&d)),
                    view.intent.direction.map_or("auto".into(), |d| lower(&d)),
                    lower(&view.intent.position),
                ),
                content: lower(&view.content),
                established: view.established.map(|kind| lower(&kind)),
                parent_context: view.parent_context.map(|kind| lower(&kind)),
                participation: view.participation.map(|kind| lower(&kind)),
                metrics_generation: layout.metrics_generation,
                context_generation: view.context_generation,
                result_generation: view.result_generation,
            }
        }),
    })
}

/// Set an inspector field on a retained node inside `document`.
pub fn document_set_field(
    document: &mut RuntimeDocument,
    node: u64,
    field: &str,
    value: &str,
) -> Result<(), AgentError> {
    let target =
        StableNodeId::new(node).ok_or_else(|| AgentError("node id 0 is reserved".into()))?;
    document
        .context_mut()
        .set_field(target, field, value)
        .map_err(AgentError)
}

fn appearance_name(appearance: ThemeAppearance) -> String {
    match appearance {
        ThemeAppearance::Light => "light",
        ThemeAppearance::Dark => "dark",
        ThemeAppearance::Custom => "custom",
    }
    .to_owned()
}

fn provenance_dump(provenance: &ThemePackageProvenance) -> ThemePackageProvenanceDump {
    ThemePackageProvenanceDump {
        base_chain: provenance
            .base_chain
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect(),
        layers: provenance
            .patch_entries
            .iter()
            .map(|(theme_id, overrides)| ThemePackageLayerDump {
                theme_id: theme_id.as_str().to_owned(),
                overrides: overrides
                    .iter()
                    .map(|(path, value)| ThemeOverrideDump {
                        path: path.clone(),
                        value: value.clone(),
                    })
                    .collect(),
            })
            .collect(),
    }
}

fn dependency_summary_dump(summary: &ThemeDependencySummary) -> ThemeDependencySummaryDump {
    ThemeDependencySummaryDump {
        total_tracked_nodes: summary.total_tracked_nodes,
        category_counts: summary
            .category_counts
            .iter()
            .map(|(category, count)| ThemeCategoryCountDump {
                category: (*category).to_owned(),
                count: *count,
            })
            .collect(),
    }
}

fn category_generations_dump(
    generations: &ThemeCategoryGenerations,
) -> ThemeCategoryGenerationsDump {
    let mut recipes = std::collections::BTreeMap::new();
    for family in ThemeRecipeFamily::ALL {
        let name = match family {
            ThemeRecipeFamily::Button => "button",
            ThemeRecipeFamily::Input => "input",
            ThemeRecipeFamily::Select => "select",
            ThemeRecipeFamily::Tabs => "tabs",
            ThemeRecipeFamily::TreeView => "tree_view",
            ThemeRecipeFamily::Menu => "menu",
            ThemeRecipeFamily::Dialog => "dialog",
            ThemeRecipeFamily::Scrollbar => "scrollbar",
            ThemeRecipeFamily::Toast => "toast",
            ThemeRecipeFamily::Shape => "shape",
            ThemeRecipeFamily::Status => "status",
            ThemeRecipeFamily::Family => "family",
        };
        recipes.insert(name.to_owned(), generations.recipes[family.index()]);
    }
    ThemeCategoryGenerationsDump {
        palette: generations.palette,
        accent: generations.accent,
        metrics: generations.metrics,
        typography_shape: generations.typography_shape,
        typography_layout: generations.typography_layout,
        effect: generations.effect,
        motion: generations.motion,
        recipes,
    }
}

fn invalidation_dump(invalidation: &LastThemeInvalidation) -> ThemeInvalidationDump {
    let (trigger, document, owner, theme_id, generation, scope_id, old_scope_id, new_scope_id) =
        match &invalidation.trigger {
            ThemeInvalidationTrigger::RootTheme {
                theme_id,
                generation,
            } => (
                "root_theme",
                None,
                None,
                Some(theme_id.as_str().to_owned()),
                Some(generation.0),
                None,
                None,
                None,
            ),
            ThemeInvalidationTrigger::DocumentTheme {
                document,
                theme_id,
                generation,
            } => (
                "document_theme",
                Some(document.get()),
                None,
                Some(theme_id.as_str().to_owned()),
                Some(generation.0),
                None,
                None,
                None,
            ),
            ThemeInvalidationTrigger::ScopePatch {
                owner,
                scope_id,
                generation,
            } => (
                "scope_patch",
                None,
                Some(owner.get()),
                None,
                Some(generation.0),
                Some(scope_id.0),
                None,
                None,
            ),
            ThemeInvalidationTrigger::ScopeRemoved {
                owner,
                parent_scope,
            } => (
                "scope_removed",
                None,
                Some(owner.get()),
                None,
                None,
                Some(parent_scope.0),
                None,
                None,
            ),
            ThemeInvalidationTrigger::ScopeReparented {
                root,
                old_scope,
                new_scope,
            } => (
                "scope_reparented",
                None,
                Some(root.get()),
                None,
                None,
                None,
                Some(old_scope.0),
                Some(new_scope.0),
            ),
        };
    ThemeInvalidationDump {
        trigger: trigger.to_owned(),
        document,
        target_document: invalidation.target_document.map(|d| d.get()),
        owner,
        scope_root: invalidation.scope_root.map(|s| s.get()),
        theme_id,
        generation,
        scope_id,
        old_scope_id,
        new_scope_id,
        changed_categories: invalidation
            .changed_mask
            .names()
            .into_iter()
            .map(str::to_owned)
            .collect(),
        changed_mask_bits: invalidation.changed_mask.bits(),
        category_generations: category_generations_dump(&invalidation.category_generations),
        candidates_invalidated: invalidation.candidates_invalidated,
        nodes_skipped_by_dependency: invalidation.nodes_skipped_by_dependency,
        scope_nodes_invalidated: invalidation.scope_nodes_invalidated,
        recipe_nodes_invalidated: invalidation.recipe_nodes_invalidated,
        layout_seeds: invalidation.layout_seeds,
        motion_policy_only: invalidation.motion_policy_only,
        resolved_style_changed: invalidation.resolved_style_changed,
        resolved_style_unchanged: invalidation.resolved_style_unchanged,
        paint_nodes_from_style: invalidation.paint_nodes_from_style,
        text_nodes_from_style: invalidation.text_nodes_from_style,
        style_text_shape_invalidations: invalidation.style_text_shape_invalidations,
        style_text_layout_invalidations: invalidation.style_text_layout_invalidations,
        layout_nodes_from_style: invalidation.layout_nodes_from_style,
        style_motion_policy_invalidations: invalidation.style_motion_policy_invalidations,
        triggered_stages: invalidation
            .triggered_stages
            .iter()
            .map(|s| (*s).to_owned())
            .collect(),
        stage_reasons: invalidation.stage_reasons.clone(),
    }
}

/// Inspect the effective theme, scope chain, color overrides, dependency mask,
/// and package provenance for `node` inside `document` (#109).
pub fn document_theme_inspect(
    document: &RuntimeDocument,
    node: u64,
    registry: Option<&ThemeRegistry>,
) -> Result<ThemeInspectDump, AgentError> {
    let target =
        StableNodeId::new(node).ok_or_else(|| AgentError("node id 0 is reserved".into()))?;
    let context = document.context();
    let inspected = context
        .inspect_node_theme_with_registry(target, registry)
        .ok_or_else(|| AgentError(format!("node {node} does not exist")))?;
    let summary = context.theme_dependency_summary();
    Ok(ThemeInspectDump {
        node: inspected.node.get(),
        document: inspected.document.get(),
        component: inspected.component,
        effective_theme_id: inspected.effective_theme_id.as_str().to_owned(),
        effective_theme_generation: inspected.effective_theme_generation.0,
        appearance: appearance_name(inspected.appearance),
        high_contrast: inspected.high_contrast,
        active_scope: inspected.active_scope.0,
        scope_generation: inspected.scope_generation.0,
        document_theme_override: inspected
            .document_theme_override
            .map(|id| id.as_str().to_owned()),
        scope_chain: inspected
            .scope_chain
            .into_iter()
            .map(|layer| ThemeScopeLayerDump {
                scope_id: layer.scope_id.0,
                owner: layer.owner.get(),
                generation: layer.generation.0,
                invalid_patch: layer.invalid_patch,
                overrides: layer
                    .overrides
                    .into_iter()
                    .map(|(path, value)| ThemeOverrideDump { path, value })
                    .collect(),
            })
            .collect(),
        color_overrides: inspected
            .color_overrides
            .into_iter()
            .map(|(role, color)| ThemeColorOverrideDump {
                role: format!("{role:?}"),
                rgba: color.as_rgba_array(),
            })
            .collect(),
        dependency_categories: inspected
            .dependency_mask
            .names()
            .into_iter()
            .map(str::to_owned)
            .collect(),
        dependency_mask_bits: inspected.dependency_mask.bits(),
        recipe_families: inspected
            .recipe_families
            .into_iter()
            .map(str::to_owned)
            .collect(),
        interaction_state: ThemeInteractionStateDump {
            hovered: inspected.interaction_state.hovered,
            active: inspected.interaction_state.active,
            focused: inspected.interaction_state.focused,
            focus_visible: inspected.interaction_state.focus_visible,
            disabled: inspected.interaction_state.disabled,
            selected: inspected.interaction_state.selected,
            checked: inspected.interaction_state.checked,
        },
        resolved_tokens: inspected
            .resolved_tokens
            .into_iter()
            .map(|token| ThemeResolvedTokenDump {
                category: token.category.to_owned(),
                name: token.name.to_owned(),
                value: token.value,
            })
            .collect(),
        transitions: inspected
            .transitions
            .into_iter()
            .map(|t| ThemeTransitionSourceDump {
                property: t.property.to_owned(),
                duration_ms: t.duration_ms,
                easing: t.easing,
                reduced_motion: t.reduced_motion,
            })
            .collect(),
        resolution_trace: inspected
            .resolution_trace
            .into_iter()
            .map(|layer| ThemeTraceLayerDump {
                layer_kind: layer.layer_kind.to_owned(),
                source: layer.source,
                theme_id: layer.theme_id,
                scope_id: layer.scope_id.map(|id| id.0),
                overridden_categories: layer
                    .overridden_categories
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            })
            .collect(),
        package_provenance: inspected.package_provenance.as_ref().map(provenance_dump),
        last_invalidation: inspected.last_invalidation.as_ref().map(invalidation_dump),
        last_invalidation_status: inspected.last_invalidation_status.map(|status| {
            ThemeNodeInvalidationStatusDump {
                affected: status.affected,
                reasons: status.reasons,
            }
        }),
        dependency_summary: dependency_summary_dump(&summary),
    })
}

/// Most recent theme or scope invalidation recorded on `document` (#109).
pub fn document_theme_invalidation(document: &RuntimeDocument) -> Option<ThemeInvalidationDump> {
    document
        .context()
        .last_theme_invalidation()
        .map(invalidation_dump)
}

/// Parse, validate, and register a JSON `ThemePackage` fail-closed; apply it to
/// `document` when `apply` is true (#109).
pub fn document_load_theme_package(
    document: &mut RuntimeDocument,
    registry: &mut ThemeRegistry,
    json: &str,
    apply: bool,
) -> Result<ThemePackageLoadDump, AgentError> {
    let compiled = registry
        .register_package_json(json)
        .map_err(|error| AgentError(error.to_string()))?;
    if apply {
        document
            .context_mut()
            .set_theme_tokens(Arc::clone(&compiled))
            .map_err(|error| AgentError(error.to_string()))?;
    }
    let identity = compiled.identity();
    let provenance = registry
        .provenance(&identity.id)
        .map(provenance_dump)
        .unwrap_or_else(|| ThemePackageProvenanceDump {
            base_chain: vec![identity.id.as_str().to_owned()],
            layers: Vec::new(),
        });
    Ok(ThemePackageLoadDump {
        theme_id: identity.id.as_str().to_owned(),
        generation: identity.generation.0,
        appearance: appearance_name(compiled.appearance()),
        display_name: compiled.display_name().to_owned(),
        applied: apply,
        provenance,
    })
}

/// Hit-test `(x, y)` against `document`'s retained world and accessibility tree.
pub fn document_hit_test(document: &RuntimeDocument, x: f32, y: f32) -> Vec<HitDump> {
    let candidates = document
        .context()
        .world()
        .hit_test_candidates(document.document(), x, y);
    scene_probe::hits(&super::accessibility_dump(document), &candidates)
}

/// Probe how `node` painted into `document`'s scene and responded to hit testing.
pub fn document_scene_probe(
    document: &RuntimeDocument,
    viewport: (f32, f32),
    node: u64,
) -> Option<SceneProbeDump> {
    let id = StableNodeId::new(node)?;
    scene_probe::probe(
        id,
        document.scene(),
        document.context().world().layout_box(id),
        viewport.0,
        viewport.1,
        |x, y| document_hit_test(document, x, y),
    )
}

fn modifiers(stroke: &KeyStroke) -> InputModifiers {
    InputModifiers {
        alt: stroke.alt,
        control: stroke.ctrl,
        meta: stroke.meta,
        shift: stroke.shift,
    }
}

/// Platform button mask for a button index, matching the hosted adapter.
pub(crate) const fn button_mask(button: i16) -> u16 {
    match button {
        0 => 1,
        1 => 4,
        2 => 2,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_runtime::view::{entity_ref, widget, with_refs};
    use nana_ui_runtime::{Button, DocumentId, List, Text};

    #[test]
    fn runtime_session_click_node_and_optional_preview() {
        let document_id = DocumentId::new(1).expect("document");
        let mut document = RuntimeDocument::new(document_id);
        let (_, button) = document
            .context_mut()
            .mount_view_root(document_id, || {
                let button = entity_ref::<Button>();
                let root = widget(List::new().label("Agent")).key("root").children((
                    widget(Text::new("idle")).key("label"),
                    widget(Button::new("Go")).key("go").entity_ref(button),
                ));
                with_refs(root, button)
            })
            .expect("root");
        let mut session = RuntimeAgentSession::new(document, 240, 160).expect("runtime session");
        assert!(
            session
                .accessibility_dump()
                .iter()
                .any(|node| node.role == "button")
        );
        let handled = session.click_node(button.stable_id().get()).expect("click");
        assert!(handled);
        if offscreen::optional().is_some() {
            let (size, pixels) = session.screenshot_rgba().expect("preview");
            assert_eq!(pixels.len(), (size.width * size.height * 4) as usize);
            assert!(pixels.iter().any(|channel| *channel != 0));
        }
    }

    #[test]
    fn runtime_session_drops_files_onto_a_drop_target() {
        use nana_ui_runtime::{FileDropEvent, Stack};
        use std::sync::{Arc, Mutex};

        let document_id = DocumentId::new(1).expect("document");
        let mut document = RuntimeDocument::new(document_id);
        let heard = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&heard);
        let (_, target) = document
            .context_mut()
            .mount_view_root(document_id, move || {
                let target = entity_ref::<Stack>();
                let log = Arc::clone(&log);
                let root = widget(Stack::fill_column(0.0))
                    .entity_ref(target)
                    .on(move |e: &FileDropEvent| log.lock().unwrap().push(e.clone()));
                with_refs(root, target)
            })
            .expect("root");
        let mut session = RuntimeAgentSession::new(document, 240, 160).expect("session");
        session.flush().expect("layout");
        session
            .document_mut()
            .context_mut()
            .set_drop_target(target, nana_ui_core::DropAccepts::files())
            .expect("drop target");
        let paths = [PathBuf::from("model.psd")];
        session
            .file_drag_xy(FileDragKind::Hover, &paths, 40.0, 40.0)
            .expect("hover");
        session
            .file_drag_xy(FileDragKind::Cancel, &paths, 0.0, 0.0)
            .expect("cancel");
        session.drop_files_xy(&paths, 40.0, 40.0).expect("drop");
        let heard = heard.lock().unwrap();
        assert!(matches!(&heard[0], FileDropEvent::Hovered { .. }));
        assert_eq!(heard[1], FileDropEvent::Left);
        assert!(matches!(&heard[2], FileDropEvent::Hovered { .. }));
        assert!(
            matches!(&heard[3], FileDropEvent::Dropped { paths: p, .. } if p[..] == paths),
            "{heard:?}"
        );
        assert_eq!(heard.len(), 4);
    }

    #[test]
    fn headless_pointer_fixture_routes_canonically_and_idle_stays_idle() {
        let document_id = DocumentId::new(1).expect("document");
        let document = RuntimeDocument::new(document_id);
        let mut session = RuntimeAgentSession::new(document, 240, 160).expect("session");
        assert!(session.flush().expect("idle flush").is_idle());
        assert_eq!(session.input_counters().events_routed, 0);

        for index in 0..1_000 {
            session
                .pointer_event(
                    PointerPhase::Move,
                    index as f32 % 240.0,
                    (index / 240) as f32,
                    0,
                    0,
                )
                .expect("canonical pointer route");
        }
        assert_eq!(session.input_counters().events_routed, 1_000);
        assert!(session.flush().expect("pointer fixture flush").is_idle());
    }

    #[test]
    fn static_document_keeps_high_frequency_empty_hover_idle() {
        let document_id = DocumentId::new(2).expect("document");
        let mut document = RuntimeDocument::new(document_id);
        document
            .context_mut()
            .mount_view_root(document_id, || widget(Text::new("static")).key("label"))
            .expect("root");
        let mut session = RuntimeAgentSession::new(document, 240, 160).expect("session");
        let _ = session.flush().expect("initial mount");
        for index in 0..240 {
            session
                .pointer_event(PointerPhase::Move, 239.0, 159.0 - (index % 2) as f32, 0, 0)
                .expect("canonical pointer route");
        }
        let update = session.flush().expect("steady pointer frame");
        assert!(
            update.is_idle(),
            "static empty hover must not schedule layout or scene work"
        );
    }

    /// A subtree taken out of paint and input settles in one frame.
    #[test]
    fn hidden_subtree_settles_to_idle_flushes() {
        use nana_ui_runtime::{PointerEventsSpec, Stack, VisibilitySpec};

        let document_id = DocumentId::new(1).expect("document");
        let mut document = RuntimeDocument::new(document_id);
        let stack = document
            .context_mut()
            .mount_view_root(document_id, || {
                widget(Stack::column(8.0)).key("chrome").children((
                    widget(Text::new("Output")).key("label"),
                    widget(Button::new("Go")).key("go"),
                ))
            })
            .ok()
            .and_then(|view| view.root::<Stack>())
            .expect("root");
        let mut session = RuntimeAgentSession::new(document, 240, 160).expect("session");
        session
            .document_mut()
            .context_mut()
            .update_component(stack, |view, _| {
                *view = view.clone().with_layout(|layout| {
                    layout.pointer_events = Some(PointerEventsSpec::None);
                    layout.paint.visibility = Some(VisibilitySpec::Hidden);
                });
            })
            .expect("hide");
        assert!(!session.flush().expect("settle").is_idle());
        for _ in 0..3 {
            assert!(session.flush().expect("steady").is_idle());
        }
    }

    /// Real GPU evidence that `CustomRenderNode::params` reaches the painter:
    /// changing only a `GpuView` palette must change the painted pixels.
    #[test]
    fn gpu_view_palette_params_reach_the_default_painter() {
        use nana_ui_renderer::default_scene_gpu_renderers;
        use nana_ui_runtime::{GpuView, GpuViewPalette};

        const WIDTH: u32 = 96;
        const HEIGHT: u32 = 96;

        let Some(mut gpu) = offscreen::optional() else {
            return;
        };
        let renderers = default_scene_gpu_renderers();
        let document_id = DocumentId::new(1).expect("document");
        let mut document = RuntimeDocument::new(document_id);
        let view = document
            .context_mut()
            .mount_view_root(document_id, || {
                widget(GpuView::new(1).palette(GpuViewPalette {
                    background: [1.0, 0.0, 0.0, 1.0],
                    accent: [1.0, 0.0, 0.0, 1.0],
                }))
                .key("view")
            })
            .ok()
            .and_then(|view| view.root::<GpuView>())
            .expect("gpu view");
        let mut session = RuntimeAgentSession::new(document, WIDTH, HEIGHT).expect("session");

        // `readback` returns RGBA; sum each channel over the whole frame.
        let mut paint = |session: &mut RuntimeAgentSession| {
            session.flush().expect("flush");
            let scene = session.document().scene().clone();
            let pixels = gpu
                .paint(
                    &scene,
                    Size::new(WIDTH, HEIGHT),
                    [0.0, 0.0, 0.0, 1.0],
                    None,
                    Some(&renderers),
                )
                .expect("offscreen paint with the gpu-view renderer");
            let (rgba_pixels, _) = pixels.as_chunks::<4>();
            rgba_pixels.iter().fold([0u64; 3], |mut acc, rgba| {
                acc[0] += u64::from(rgba[0]);
                acc[1] += u64::from(rgba[1]);
                acc[2] += u64::from(rgba[2]);
                acc
            })
        };

        let red = paint(&mut session);
        assert!(
            red[0] > red[1] && red[0] > red[2],
            "the red palette must paint red-dominant, got {red:?}"
        );

        session
            .document_mut()
            .context_mut()
            .update_component(view, |view, _| {
                view.palette = GpuViewPalette {
                    background: [0.0, 1.0, 0.0, 1.0],
                    accent: [0.0, 1.0, 0.0, 1.0],
                };
                view.invalidate_content();
            })
            .expect("recolor");
        let green = paint(&mut session);
        assert!(
            green[1] > green[0] && green[1] > green[2],
            "the recolored palette must reach the painter, got {green:?}"
        );
    }

    /// Real GPU evidence that resident scrollbar chrome lands on the scrollport
    /// edge: the right-hand columns must brighten once the bar is drawn.
    #[test]
    fn resident_scrollbar_paints_pixels_on_the_scrollport_edge() {
        use nana_ui_core::ScrollbarVisibility;
        use nana_ui_runtime::{LengthSpec, NodeStyle, ScrollAxes, ScrollView, Text};

        const WIDTH: u32 = 160;
        const HEIGHT: u32 = 120;

        let Some(mut gpu) = offscreen::optional() else {
            return;
        };
        let document_id = DocumentId::new(1).expect("document");
        let mut document = RuntimeDocument::new(document_id);
        let mut viewport = NodeStyle::default();
        {
            let layout = std::sync::Arc::make_mut(&mut viewport.layout);
            layout.width = Some(LengthSpec::Px(WIDTH as f32));
            layout.height = Some(LengthSpec::Px(HEIGHT as f32));
        }
        let scroll = document
            .context_mut()
            .mount_view_root(document_id, || {
                let rows = (0..8)
                    .map(|index| {
                        let mut row = NodeStyle::default();
                        {
                            let layout = std::sync::Arc::make_mut(&mut row.layout);
                            layout.width = Some(LengthSpec::Fill);
                            layout.height = Some(LengthSpec::Px(40.0));
                        }
                        widget(Text::new(format!("Row {index}")).style(row))
                            .key(format!("row-{index}"))
                    })
                    .collect::<Vec<_>>();
                widget(
                    ScrollView::new(ScrollAxes::Vertical)
                        .scrollbars(ScrollbarVisibility::Always)
                        .style(viewport),
                )
                .key("scroll")
                .children(rows)
            })
            .ok()
            .and_then(|view| view.root::<ScrollView>())
            .expect("scroll view");
        let mut session = RuntimeAgentSession::new(document, WIDTH, HEIGHT).expect("session");

        // Brightness of the rightmost track-thick band versus the same band on
        // the opposite edge, which never carries chrome.
        let mut edges = |session: &mut RuntimeAgentSession| {
            session.flush().expect("flush");
            let scene = session.document().scene().clone();
            let pixels = gpu
                .paint(
                    &scene,
                    Size::new(WIDTH, HEIGHT),
                    [0.0, 0.0, 0.0, 1.0],
                    None,
                    None,
                )
                .expect("offscreen paint");
            let band = nana_ui_core::SCROLLBAR_METRICS.thickness as u32;
            let mut right = 0u64;
            let mut left = 0u64;
            for y in 0..HEIGHT {
                for x in 0..WIDTH {
                    let offset = ((y * WIDTH + x) * 4) as usize;
                    let luma = u64::from(pixels[offset])
                        + u64::from(pixels[offset + 1])
                        + u64::from(pixels[offset + 2]);
                    if x >= WIDTH - band {
                        right += luma;
                    } else if x < band {
                        left += luma;
                    }
                }
            }
            (left, right)
        };

        let (left, right) = edges(&mut session);
        assert!(
            right > left,
            "the resident bar must brighten the right edge: left {left}, right {right}"
        );

        session
            .document_mut()
            .context_mut()
            .update_component(scroll, |scroll, _| {
                scroll.scrollbars = Some(ScrollbarVisibility::Hidden);
            })
            .expect("hide bars");
        let (_, hidden_right) = edges(&mut session);
        assert!(
            hidden_right < right,
            "hiding the bar must remove those pixels: {hidden_right} vs {right}"
        );
    }

    /// Real GPU evidence for what the scrollbar redesign answers: content
    /// used to paint over the bar. Opaque red rows fill the scrollport, and
    /// the pixel at the thumb's centre must be the thumb's, not the rows'.
    #[test]
    fn opaque_rows_do_not_cover_the_scrollbar_thumb() {
        use nana_ui_core::ScrollbarVisibility;
        use nana_ui_runtime::scene_contract::ScrollbarBars;
        use nana_ui_runtime::{LengthSpec, NodeStyle, ScrollAxes, ScrollView, Stack};

        const WIDTH: u32 = 160;
        const HEIGHT: u32 = 120;

        let Some(mut gpu) = offscreen::optional() else {
            return;
        };
        let document_id = DocumentId::new(1).expect("document");
        let mut document = RuntimeDocument::new(document_id);
        let mut viewport = NodeStyle::default();
        {
            let layout = std::sync::Arc::make_mut(&mut viewport.layout);
            layout.width = Some(LengthSpec::Px(WIDTH as f32));
            layout.height = Some(LengthSpec::Px(HEIGHT as f32));
        }
        let scroll = document
            .context_mut()
            .mount_view_root(document_id, || {
                let rows = (0..8)
                    .map(|index| {
                        widget(Stack::row(0.0).with_layout(|layout| {
                            layout.width = Some(LengthSpec::Fill);
                            layout.height = Some(LengthSpec::Px(40.0));
                            layout.paint_colors.background =
                                Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0]));
                        }))
                        .key(format!("row-{index}"))
                    })
                    .collect::<Vec<_>>();
                widget(
                    ScrollView::new(ScrollAxes::Vertical)
                        .scrollbars(ScrollbarVisibility::Always)
                        .style(viewport),
                )
                .key("scroll")
                .children(rows)
            })
            .ok()
            .and_then(|view| view.root::<ScrollView>())
            .expect("scroll view");
        let mut session = RuntimeAgentSession::new(document, WIDTH, HEIGHT).expect("session");
        session.flush().expect("flush");
        let Some(ScrollbarBars {
            vertical: Some(bar),
            ..
        }) = session
            .document()
            .context()
            .world()
            .scrollbar_bars(scroll.stable_id())
        else {
            panic!("a resident bar");
        };
        let scene = session.document().scene().clone();
        let pixels = gpu
            .paint(
                &scene,
                Size::new(WIDTH, HEIGHT),
                [0.0, 0.0, 0.0, 1.0],
                None,
                None,
            )
            .expect("offscreen paint");
        let x = (bar.thumb.x + bar.thumb.width / 2.0) as u32;
        let y = (bar.thumb.y + bar.thumb.height / 2.0) as u32;
        let offset = ((y * WIDTH + x) * 4) as usize;
        let [r, g, b] = [pixels[offset], pixels[offset + 1], pixels[offset + 2]];
        assert!(
            !(r > 200 && g < 80 && b < 80),
            "the thumb is covered by the red rows at ({x}, {y}): {r} {g} {b}"
        );
        let row = ((y * WIDTH + 20) * 4) as usize;
        assert!(
            pixels[row] > 200 && pixels[row + 1] < 80,
            "the rows themselves are red: {:?}",
            &pixels[row..row + 3]
        );
    }

    #[test]
    fn divider_and_radio_selection_reach_pixels() {
        use nana_ui_core::FlexDirection;
        use nana_ui_runtime::{
            Card, Divider, LengthSpec, NodeStyle, SegmentedControl, SegmentedOption,
        };

        const WIDTH: u32 = 320;
        const HEIGHT: u32 = 360;

        if offscreen::optional().is_none() {
            return;
        }
        let document_id = DocumentId::new(1).expect("document");
        let mut document = RuntimeDocument::new(document_id);
        let mut column = NodeStyle::default();
        {
            let layout = std::sync::Arc::make_mut(&mut column.layout);
            layout.width = Some(LengthSpec::Px(WIDTH as f32));
            layout.height = Some(LengthSpec::Px(HEIGHT as f32));
            layout.direction = Some(FlexDirection::Column);
            layout.gap = Some(LengthSpec::Px(12.0));
            layout.padding = Some(LengthSpec::Px(16.0));
        }
        let (_, (radios, first, second, divider)) = document
            .context_mut()
            .mount_view_root(document_id, || {
                let refs = (
                    entity_ref::<SegmentedControl>(),
                    entity_ref::<SegmentedOption>(),
                    entity_ref::<SegmentedOption>(),
                    entity_ref::<Divider>(),
                );
                let root = widget(Card::new().style(column)).key("root").children((
                    widget(SegmentedControl::radio_group())
                        .key("radios")
                        .entity_ref(refs.0)
                        .children((
                            widget(SegmentedOption::new("Automatic"))
                                .key("auto")
                                .entity_ref(refs.1),
                            widget(SegmentedOption::new("Manual"))
                                .key("manual")
                                .entity_ref(refs.2),
                        )),
                    widget(Divider::horizontal())
                        .key("divider")
                        .entity_ref(refs.3),
                ));
                with_refs(root, refs)
            })
            .expect("root");
        document
            .context_mut()
            .set_segmented_options(radios, vec![first, second], Some(second))
            .expect("select");

        let mut session = RuntimeAgentSession::new(document, WIDTH, HEIGHT).expect("session");
        let boxes = |session: &RuntimeAgentSession, id| {
            session
                .document()
                .context()
                .world()
                .layout_box(id)
                .expect("layout")
        };
        let rule = boxes(&session, divider.stable_id());
        let unselected = boxes(&session, first.stable_id());
        let selected = boxes(&session, second.stable_id());
        let (_, pixels) = session.screenshot_rgba().expect("pixels");
        let luma = |x: f32, y: f32| {
            let offset = ((y.round() as u32 * WIDTH + x.round() as u32) * 4) as usize;
            u32::from(pixels[offset])
                + u32::from(pixels[offset + 1])
                + u32::from(pixels[offset + 2])
        };

        let row = luma(rule.x + rule.width * 0.5, rule.y);
        let above = luma(rule.x + rule.width * 0.5, rule.y - 4.0);
        assert!(
            row > above,
            "the hairline rule must paint its own row: {row} vs {above}"
        );

        // The ring sits a fixed inset in from the option's leading edge; only
        // the selected one carries a filled dot at its center.
        let dot_x = |option: nana_ui_runtime::LayoutBox| {
            option.x
                + nana_ui_core::RADIO_ROW_INSET
                + nana_ui_core::ControlSize::Medium.indicator_size() / 2.0
        };
        let selected_dot = luma(dot_x(selected), selected.y + selected.height * 0.5);
        let empty_ring = luma(dot_x(unselected), unselected.y + unselected.height * 0.5);
        assert!(
            selected_dot > empty_ring,
            "only the selected radio fills its ring: {selected_dot} vs {empty_ring}"
        );
    }

    #[test]
    fn runtime_session_registers_enabled_component_descriptors_and_hooks() {
        use nana_ui_runtime::ComponentTypeId;
        use nana_ui_widgets::RangeField;

        let document_id = DocumentId::new(1).expect("document");
        let mut document = RuntimeDocument::new(document_id);
        let (_, range) = document
            .context_mut()
            .mount_view_root(document_id, || {
                let range = entity_ref::<RangeField>();
                let root = widget(RangeField::new(25.0, 0.0, 100.0, 5.0))
                    .key("range")
                    .entity_ref(range);
                with_refs(root, range)
            })
            .expect("mount");

        let mut session = RuntimeAgentSession::new(document, 240, 120).expect("session");
        assert_eq!(
            session
                .document()
                .context()
                .resolve_component_tag("range-field")
                .map(ComponentTypeId::as_str),
            Some("nana.range-field")
        );

        let inspected = session
            .inspect(range.stable_id().get())
            .expect("widget inspect hook should be wired");
        assert_eq!(inspected.control.as_deref(), Some("Slider"));
        assert!(inspected.fields.iter().any(|field| field.name == "value"));

        session
            .set_field(range.stable_id().get(), "value", "75")
            .expect("widget edit hook should be wired");
        let after = session
            .inspect(range.stable_id().get())
            .expect("widget inspect hook should reflect edited value");
        let value_field = after
            .fields
            .iter()
            .find(|field| field.name == "value")
            .expect("value field");
        assert_eq!(value_field.value, "75.0");

        #[cfg(feature = "components")]
        {
            assert_eq!(
                session
                    .document()
                    .context()
                    .resolve_component_tag("workspace")
                    .map(ComponentTypeId::as_str),
                Some("nana.workspace")
            );
            assert_eq!(
                session
                    .document()
                    .context()
                    .resolve_component_tag("area-layout")
                    .map(ComponentTypeId::as_str),
                Some("nana.area-layout")
            );
            let caps = nana_ui_runtime::__framework::cx_capabilities(session.document().context());
            assert!(
                caps.get::<nana_ui_runtime::__framework::hooks::MenuBarOps>()
                    .is_some(),
                "shell MenuBarOps capability should be wired when components/shell is enabled"
            );
            assert!(
                caps.get::<nana_ui_runtime::__framework::hooks::TouchTextDragOps>()
                    .is_some(),
                "widget TouchTextDragOps capability should be wired when components/rich-text is enabled"
            );
        }
    }
}
