//! A read-only diagram as a component of its own (feature `diagram`).
//!
//! [`DiagramView`] shows one diagram from a typed model
//! ([`nana_ui_diagram::typed`]) or from Mermaid source, with some nodes and
//! edges emphasised ([`Emphasis`]). It lays the diagram out with the node's
//! own font and the installed text engine, takes at most its natural width
//! and scales down, never up, to fit the width it is given; its height
//! follows. The drawing is centred in the content box. Colours, radii and
//! line weights are theme roles, so a theme switch re-records the drawing
//! without laying it out again. It takes no input.
//!
//! Its accessible name is the caller's label (or "diagram"), and its
//! description the caller's description or the diagram's element counts.

use std::sync::{Arc, Mutex, OnceLock};

use nana_ui_diagram::typed::StateDiagram;
use nana_ui_diagram::{
    DiagramError, DiagramMetrics, DiagramScene, Emphasis, FixedMeasure, FontSpec, Limits, Parsed,
    Summary, TextMeasure,
};

use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, ComponentView, InteractionState, LayoutBox, LengthSpec,
    MutationQueue, NodeKind, NodeStyle, StableNodeId, UiWorld,
};

/// What a [`DiagramView`] draws: the model as given, which equality and
/// caches compare, and what it parsed or built into.
#[derive(Debug)]
struct Prepared {
    source: Source,
    parsed: Parsed,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Source {
    Mermaid(Arc<str>),
    State(StateDiagram),
}

impl PartialEq for Prepared {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

/// A read-only diagram. See the [module docs](self).
#[derive(Debug, Clone, PartialEq)]
pub struct DiagramView {
    prepared: Arc<Prepared>,
    emphasis: Arc<Emphasis>,
    label: Option<Arc<str>>,
    description: Option<Arc<str>>,
    style: NodeStyle,
}

impl DiagramView {
    /// A state diagram from its typed model. Fails as
    /// [`StateDiagram::build`] does under [`Limits::DEFAULT`].
    pub fn state(diagram: StateDiagram) -> Result<Self, DiagramError> {
        let parsed = diagram.build(&Limits::DEFAULT)?;
        Ok(Self::prepared(Source::State(diagram), parsed))
    }

    /// Any diagram Mermaid source describes. Fails where
    /// [`nana_ui_diagram::parse`] does under [`Limits::DEFAULT`].
    pub fn mermaid(source: impl Into<Arc<str>>) -> Result<Self, DiagramError> {
        let source = source.into();
        let parsed = nana_ui_diagram::parse(&source, &Limits::DEFAULT)?;
        Ok(Self::prepared(Source::Mermaid(source), parsed))
    }

    fn prepared(source: Source, parsed: Parsed) -> Self {
        Self {
            prepared: Arc::new(Prepared { source, parsed }),
            emphasis: Arc::new(Emphasis::NONE),
            label: None,
            description: None,
            style: NodeStyle::default(),
        }
    }

    /// Emphasise these nodes and edges, by id.
    pub fn emphasis(mut self, emphasis: Emphasis) -> Self {
        self.emphasis = Arc::new(emphasis);
        self
    }

    /// The accessible name. Without one the view is named "diagram", or by
    /// a Mermaid diagram's own title.
    pub fn label(mut self, label: impl Into<Arc<str>>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// The accessible description. Without one it is the element counts.
    pub fn description(mut self, description: impl Into<Arc<str>>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    /// Element counts of the diagram.
    pub fn summary(&self) -> Summary {
        self.prepared.parsed.summary()
    }

    fn accessibility(&self, world: &UiWorld) -> AccessibilityState {
        let strings = world.framework_strings();
        let meta = &self.prepared.parsed.meta;
        let label = self
            .label
            .clone()
            .or_else(|| {
                meta.acc_title
                    .as_deref()
                    .or(meta.title.as_deref())
                    .map(Arc::from)
            })
            .unwrap_or_else(|| Arc::clone(&strings.diagram_label));
        let summary = self.summary();
        let description = self
            .description
            .clone()
            .or_else(|| meta.acc_descr.as_deref().map(Arc::from))
            .or_else(|| {
                (summary.nodes > 0).then(|| {
                    Arc::from(nana_ui_core::framework_strings::fill(
                        &strings.diagram_summary,
                        &[("nodes", &summary.nodes), ("edges", &summary.edges)],
                    ))
                })
            });
        AccessibilityState {
            role: AccessibilityRole::Image,
            label: Some(label),
            description,
            ..AccessibilityState::default()
        }
    }
}

/// Visual state of a [`DiagramView`] node: what to draw and what to
/// emphasise. Equal visuals lay out once.
#[derive(Debug, Clone, PartialEq)]
pub struct DiagramViewVisual {
    prepared: Arc<Prepared>,
    emphasis: Arc<Emphasis>,
}

impl nana_ui_runtime::scene_contract::WidgetVisual for DiagramViewVisual {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn dyn_eq(&self, other: &dyn std::any::Any) -> bool {
        other.downcast_ref::<Self>() == Some(self)
    }

    fn replaced_by(
        &self,
        _world: &mut UiWorld,
        _id: StableNodeId,
        next: Option<&nana_ui_runtime::scene_contract::WidgetVisualHandle>,
    ) -> nana_ui_runtime::scene_contract::VisualReplace {
        // Emphasis only recolours; a new model can change the size.
        nana_ui_runtime::scene_contract::VisualReplace {
            remeasure: next
                .and_then(|next| next.downcast_ref::<Self>())
                .is_none_or(|next| self.prepared != next.prepared),
            ..nana_ui_runtime::scene_contract::VisualReplace::NONE
        }
    }

    fn introduced(
        &self,
        _world: &mut UiWorld,
        _id: StableNodeId,
    ) -> nana_ui_runtime::scene_contract::VisualReplace {
        nana_ui_runtime::scene_contract::VisualReplace {
            remeasure: true,
            ..nana_ui_runtime::scene_contract::VisualReplace::NONE
        }
    }

    fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::COLOR_ANY
            .union(nana_ui_core::ThemeDependencyMask::METRICS)
            .union(nana_ui_core::ThemeDependencyMask::TYPOGRAPHY_ANY)
    }

    fn measure_replaced_content(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        available_width: f32,
    ) -> Option<[f32; 2]> {
        let scene = DiagramView::scene(world, id, self)?;
        Some(content_size(&scene, available_width))
    }

    fn paint(
        &self,
        ctx: &nana_ui_runtime::scene_contract::WidgetPaintCtx<'_>,
    ) -> nana_ui_runtime::scene_contract::WidgetPaintOutput {
        let mut out = nana_ui_runtime::scene_contract::WidgetPaintOutput::new();
        out.root_paint = nana_ui_runtime::scene_contract::RootSurfacePaint::CssOnly;
        let Some(scene) = DiagramView::scene(ctx.world, ctx.id, self) else {
            return out;
        };
        let content = ctx.content;
        let drawing = crate::diagram_record::DiagramDrawing::project(
            ctx.world,
            &scene,
            fit_scale(scene.size[0], content.width),
        );
        let [width, height] = drawing.size;
        out.push(
            1,
            nana_ui_runtime::scene_contract::WidgetPaintOp::Vector {
                bounds: LayoutBox {
                    x: content.x + (content.width - width).max(0.0) * 0.5,
                    y: content.y,
                    width,
                    height,
                },
                recording: Arc::clone(&drawing.recording),
            },
        );
        out
    }
}

/// How far a diagram `natural` wide shrinks to fit `available`: never up.
fn fit_scale(natural: f32, available: f32) -> f32 {
    if natural > 0.0 && available.is_finite() {
        (available.max(0.0) / natural).min(1.0)
    } else {
        1.0
    }
}

/// The content size of a diagram view `available` wide.
pub(crate) fn content_size(scene: &DiagramScene, available: f32) -> [f32; 2] {
    let scale = fit_scale(scene.size[0], available);
    [scene.size[0] * scale, scene.size[1] * scale]
}

impl ComponentView for DiagramView {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::DIAGRAM_VIEW.type_id);

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "diagram-view".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let visual = DiagramViewVisual {
            prepared: Arc::clone(&self.prepared),
            emphasis: Arc::clone(&self.emphasis),
        };
        if world.widget_visual_as::<DiagramViewVisual>(id) != Some(&visual) {
            mutations.set_widget_visual(id, Some(visual));
        }
        let mut style = self.style.clone();
        let layout = Arc::make_mut(&mut style.layout);
        layout.width.get_or_insert(LengthSpec::Fill);
        layout.height = None;
        project_common(
            id,
            world,
            mutations,
            &style,
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            self.accessibility(world),
        );
    }
}

/// Laid-out scenes by everything they depend on.
type LayoutKey = (Source, Emphasis, u64);

fn layout_cache() -> &'static Mutex<Vec<(LayoutKey, Arc<DiagramScene>)>> {
    static CACHE: OnceLock<Mutex<Vec<(LayoutKey, Arc<DiagramScene>)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

const LAYOUT_CACHE_CAP: usize = 64;

impl DiagramView {
    /// `visual`'s diagram laid out at its natural size in `id`'s font, with
    /// the installed text engine measuring when there is one. `None` when
    /// the diagram does not fit [`Limits::DEFAULT`] once laid out.
    pub(crate) fn scene(
        world: &UiWorld,
        id: StableNodeId,
        visual: &DiagramViewVisual,
    ) -> Option<Arc<DiagramScene>> {
        let style = nana_ui_runtime::__framework::world_computed_style(world, id);
        let font_size = style
            .map(|style| style.font_size)
            .filter(|size| size.is_finite() && *size > 0.0)
            .unwrap_or(nana_ui_core::TypographyTokens::DEFAULT.body);
        let metrics = DiagramMetrics::from_font_size(font_size);
        let engine = nana_ui_runtime::__framework::world_paint_text_engine(world).zip(style);
        let measure_key = engine.map_or(0, |(engine, style)| {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (Arc::as_ptr(engine) as usize).hash(&mut hasher);
            {
                use nana_text::TextEngine as _;
                nana_text::lock_text_engine(engine)
                    .font_generation()
                    .get()
                    .hash(&mut hasher);
            }
            style.font_family.hash(&mut hasher);
            style.letter_spacing.to_bits().hash(&mut hasher);
            hasher.finish()
        });
        let key: LayoutKey = (
            visual.prepared.source.clone(),
            (*visual.emphasis).clone(),
            measure_key ^ metrics.key().rotate_left(17),
        );
        {
            let mut cache = layout_cache()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(at) = cache.iter().position(|(k, _)| *k == key) {
                // Most recently used last.
                let hit = cache.remove(at);
                let scene = Arc::clone(&hit.1);
                cache.push(hit);
                return Some(scene);
            }
        }
        let measured;
        let measure: &dyn TextMeasure = match engine {
            Some((engine, style)) => {
                measured = EngineMeasure {
                    engine,
                    style,
                    key: measure_key,
                };
                &measured
            }
            None => &FixedMeasure,
        };
        let scene = nana_ui_diagram::layout_with(
            &visual.prepared.parsed,
            measure,
            &metrics,
            &Limits::DEFAULT,
            &visual.emphasis,
        )
        .ok()
        .map(Arc::new)?;
        let mut cache = layout_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cache.len() >= LAYOUT_CACHE_CAP {
            cache.remove(0);
        }
        cache.push((key, Arc::clone(&scene)));
        Some(scene)
    }
}

/// Grapheme advances from the installed text engine in the node's style.
struct EngineMeasure<'a> {
    engine: &'a nana_text::SharedTextEngine,
    style: &'a nana_ui_runtime::ComputedStyle,
    key: u64,
}

impl TextMeasure for EngineMeasure<'_> {
    fn key(&self) -> u64 {
        self.key
    }

    fn advances(&self, text: &str, font: FontSpec) -> Vec<f32> {
        let mut measured = self.style.clone();
        measured.font_size = font.size;
        measured.font_weight = Some(font.weight);
        measured.italic = font.italic;
        // A diagram run is one unwrapped horizontal line.
        measured.writing_mode = nana_ui_core::WritingModeSpec::HorizontalTb;
        let advances = nana_ui_runtime::__framework::text_engine_shaper::grapheme_advances(
            self.engine,
            text,
            &measured,
        );
        use unicode_segmentation::UnicodeSegmentation as _;
        if advances.len() == text.graphemes(true).count() {
            advances
        } else {
            FixedMeasure.advances(text, font)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_diagram::typed::{Direction, StateKind, StateNode, StateTransition};
    use nana_ui_runtime::AppContext;
    use nana_ui_runtime::{DocumentId, LayoutViewport};

    fn graph() -> StateDiagram {
        StateDiagram::new(Direction::LR)
            .state(StateNode::new("start").kind(StateKind::Start))
            .state(StateNode::new("tracking").label("Tracking"))
            .state(StateNode::new("holding").label("Holding"))
            .transition(StateTransition::new("start", "tracking"))
            .transition(
                StateTransition::new("tracking", "holding")
                    .id("lost")
                    .label("lost"),
            )
            .transition(StateTransition::new("holding", "tracking").id("found"))
    }

    fn mount(width: f32, view: DiagramView) -> (AppContext, nana_ui_runtime::Entity<DiagramView>) {
        let document = DocumentId::new(1).unwrap();
        let mut context = AppContext::new();
        let diagram = context.create_component(document, view).unwrap();
        context
            .layout_document(document, LayoutViewport::new(width, 2000.0))
            .unwrap();
        (context, diagram)
    }

    #[test]
    fn broken_models_fail_at_construction() {
        let dangling = graph().transition(StateTransition::new("holding", "gone"));
        assert!(matches!(
            DiagramView::state(dangling),
            Err(DiagramError::UnknownId { .. })
        ));
        assert!(DiagramView::mermaid("notADiagram\n  x").is_err());
        assert!(DiagramView::mermaid("stateDiagram-v2\n  [*] --> A").is_ok());
    }

    #[test]
    fn views_compare_by_model_and_emphasis() {
        let a = DiagramView::state(graph()).unwrap();
        let b = DiagramView::state(graph()).unwrap();
        assert_eq!(a, b);
        assert_ne!(
            a.clone(),
            b.clone().emphasis(Emphasis::new().node("holding"))
        );
        let a = DiagramViewVisual {
            prepared: Arc::clone(&a.prepared),
            emphasis: Arc::new(Emphasis::NONE),
        };
        let b = DiagramViewVisual {
            prepared: Arc::clone(&b.prepared),
            emphasis: Arc::new(Emphasis::NONE),
        };
        assert_eq!(a, b);
    }

    #[test]
    fn the_view_takes_its_natural_size_and_shrinks_to_fit() {
        let (context, diagram) = mount(2000.0, DiagramView::state(graph()).unwrap());
        let world = context.world();
        let id = diagram.stable_id();
        let visual = world.widget_visual_as::<DiagramViewVisual>(id).unwrap();
        let scene = DiagramView::scene(world, id, visual).unwrap();
        let wide = world.canonical_layout_box(id).unwrap();
        assert!(
            (wide.height - scene.size[1]).abs() < 0.5,
            "{wide:?} {:?}",
            scene.size
        );

        let narrow_width = scene.size[0] * 0.5;
        let (context, diagram) = mount(narrow_width, DiagramView::state(graph()).unwrap());
        let narrow = context
            .world()
            .canonical_layout_box(diagram.stable_id())
            .unwrap();
        assert!(
            (narrow.height - scene.size[1] * 0.5).abs() < 1.0,
            "{narrow:?} {:?}",
            scene.size
        );
        let [w, h] = content_size(&scene, narrow_width);
        assert!((w - narrow_width).abs() < 0.01 && (h - scene.size[1] * 0.5).abs() < 0.01);
        assert_eq!(content_size(&scene, f32::INFINITY), scene.size);
    }

    #[test]
    fn it_paints_one_vector_recording_fitted_and_centred() {
        let (context, diagram) = mount(2000.0, DiagramView::state(graph()).unwrap());
        let world = context.world();
        let id = diagram.stable_id();
        let scene = DiagramView::scene(world, id, world.widget_visual_as(id).unwrap()).unwrap();
        let content = world.canonical_layout_box(id).unwrap();
        let paint = world.widget_paint(id).unwrap();
        let vectors: Vec<_> = paint
            .ops
            .iter()
            .filter_map(|tagged| match &tagged.op {
                nana_ui_runtime::scene_contract::WidgetPaintOp::Vector { bounds, recording } => {
                    Some((*bounds, recording))
                }
                _ => None,
            })
            .collect();
        assert_eq!(vectors.len(), 1);
        let (bounds, recording) = vectors[0];
        assert!(!recording.behind_children.is_empty());
        assert!((bounds.width - scene.size[0]).abs() < 0.01);
        assert!(
            (bounds.x - (content.width - scene.size[0]) * 0.5).abs() < 0.5,
            "{bounds:?}"
        );
    }

    #[test]
    fn emphasis_recolours_without_moving() {
        let (context, diagram) = mount(2000.0, DiagramView::state(graph()).unwrap());
        let world = context.world();
        let id = diagram.stable_id();
        let plain = DiagramView::scene(world, id, world.widget_visual_as(id).unwrap()).unwrap();
        let emphasized = DiagramViewVisual {
            prepared: Arc::clone(
                &world
                    .widget_visual_as::<DiagramViewVisual>(id)
                    .unwrap()
                    .prepared,
            ),
            emphasis: Arc::new(Emphasis::new().node("holding").edge("lost")),
        };
        let marked = DiagramView::scene(world, id, &emphasized).unwrap();
        assert_eq!(plain.size, marked.size);
        assert_ne!(plain.items, marked.items);
    }

    #[test]
    fn it_names_and_describes_itself() {
        let (context, diagram) = mount(
            800.0,
            DiagramView::state(graph())
                .unwrap()
                .label("Presence")
                .emphasis(Emphasis::new().node("holding")),
        );
        let world = context.world();
        let a11y = world.accessibility(diagram.stable_id()).unwrap();
        assert_eq!(a11y.role, AccessibilityRole::Image);
        assert_eq!(a11y.label.as_deref(), Some("Presence"));
        let description = a11y.description.as_deref().unwrap();
        assert!(
            description.contains('3') && description.contains('3'),
            "{description}"
        );
    }
}
