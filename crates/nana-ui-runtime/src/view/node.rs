//! Elements, fragments, and the builder that lowers them into one retained
//! commit.

use std::any::{Any, TypeId};
use std::borrow::Cow;
use std::panic::Location;
use std::sync::Arc;

use super::prop::{FieldWrite, IntoProp};
use super::reactive::{self, EffectKey, EffectTarget, FragmentId, ScopeKey, Signal, SignalKey};
use crate::{
    AppContext, ComponentView, Entity, FrameworkError, MutationQueue, StableNodeId, UiBuilder,
    View, ViewContext,
};

pub const UNBUILT: StableNodeId = match StableNodeId::new(u64::MAX) {
    Some(id) => id,
    None => panic!("u64::MAX is a valid stable id"),
};

pub(crate) struct DirectBinding<C> {
    pub(crate) source: SignalKey,
    pub(crate) apply: fn(&mut C, &dyn Any),
    pub(crate) differs: fn(&C, &dyn Any) -> bool,
    pub(crate) field: &'static str,
    pub(crate) site: &'static Location<'static>,
}

/// One closure-driven field, evaluated once per run: [`Self::evaluate`]
/// computes the value and keeps it, [`Self::write`] hands it to the staged
/// copy.
pub(crate) trait DynProp<C>: Send {
    /// Compute the value; true when it differs from `current`'s field.
    fn evaluate(&mut self, current: &C) -> bool;
    fn write(&mut self, target: &mut C);
    fn discard(&mut self);
}

pub(crate) struct DynBinding<C> {
    pub(crate) prop: Box<dyn DynProp<C>>,
    pub(crate) field: &'static str,
    pub(crate) site: &'static Location<'static>,
}

/// [`El::bind`]: an arbitrary edit, so it always counts as a change.
struct BindProp<F>(F);

impl<C, F: FnMut(&mut C) + Send> DynProp<C> for BindProp<F> {
    fn evaluate(&mut self, _: &C) -> bool {
        true
    }

    fn write(&mut self, target: &mut C) {
        (self.0)(target)
    }

    fn discard(&mut self) {}
}

/// Every dynamic field of one node. They share one effect: a change to any
/// input evaluates all of them against the retained view; only when one
/// differs is the view copied, written and projected, once.
pub struct NodeBindings<C> {
    /// Dynamic Layer 0 -> Layer 1 -> Layer 2 style composition (`view/style.rs`),
    /// always evaluated and written BEFORE Layer 3 (`direct` / `dynamic`)
    /// reactive bindings so toggling `.class_when()` / `:hover` / hot styles
    /// never clobbers reactive Rust layout/paint props.
    pub(crate) composed_style: Option<DynBinding<C>>,
    pub(crate) direct: Vec<DirectBinding<C>>,
    pub(crate) dynamic: Vec<DynBinding<C>>,
    /// The responsive rule the element's `@container` classes give it
    /// (`view/style.rs`), sent with the node's own changes. Not a field: it
    /// moves only with the classes the bindings above evaluate.
    pub(crate) responsive: Option<super::style::ResponsiveBinding>,
    /// Interactive pseudo-state signal (`:hover` / `:focus` / `:focus-visible` / `:active`).
    pub(crate) interactive: Option<super::style::InteractiveStyleBinding>,
    /// Dynamic CSS transitions & keyframe animations bound to this node.
    pub(crate) motion: Option<super::style::MotionBinding>,
}

impl<C> Default for NodeBindings<C> {
    fn default() -> Self {
        Self {
            composed_style: None,
            direct: Vec::new(),
            dynamic: Vec::new(),
            responsive: None,
            interactive: None,
            motion: None,
        }
    }
}

impl<C> NodeBindings<C> {
    fn is_empty(&self) -> bool {
        self.composed_style.is_none() && self.direct.is_empty() && self.dynamic.is_empty()
    }

    /// The first run, on the component before it is created.
    pub(crate) fn apply(&mut self, target: &mut C) {
        if let Some(style) = &mut self.composed_style {
            style.prop.evaluate(target);
            style.prop.write(target);
        }
        for binding in &self.direct {
            let cell = reactive::read_cell(binding.source, binding.site, true);
            (binding.apply)(target, &*cell);
        }
        for binding in &mut self.dynamic {
            binding.prop.evaluate(target);
            binding.prop.write(target);
        }
    }

    /// Evaluate every binding against the retained view, tracking what they
    /// read. True when any field would change.
    pub(crate) fn evaluate(&mut self, current: &C) -> bool {
        let mut changed = false;
        if let Some(style) = &mut self.composed_style {
            changed |= style.prop.evaluate(current);
        }
        for binding in &self.direct {
            let cell = reactive::read_cell(binding.source, binding.site, true);
            changed |= (binding.differs)(current, &*cell);
        }
        for binding in &mut self.dynamic {
            changed |= binding.prop.evaluate(current);
        }
        changed
    }

    /// Write what [`Self::evaluate`] computed into a staged copy.
    pub(crate) fn write(&mut self, target: &mut C) {
        if let Some(style) = &mut self.composed_style {
            style.prop.write(target);
        }
        for binding in &self.direct {
            let cell = reactive::read_cell(binding.source, binding.site, false);
            (binding.apply)(target, &*cell);
        }
        for binding in &mut self.dynamic {
            binding.prop.write(target);
        }
    }

    fn discard(&mut self) {
        if let Some(style) = &mut self.composed_style {
            style.prop.discard();
        }
        for binding in &mut self.dynamic {
            binding.prop.discard();
        }
    }
}

/// What [`AppContext::view_bindings`] reports for one node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeBindingInfo {
    /// Where the element was declared.
    pub element: &'static Location<'static>,
    /// `Component.field` and where its binding was declared.
    pub fields: Vec<(&'static str, &'static Location<'static>)>,
    /// The `.vue` source location, when this node came from an SFC template.
    pub source: Option<SourceLocation>,
    /// The `.vue` source location for each bound field, when available.
    pub source_fields: Vec<(&'static str, SourceLocation)>,
}

/// A source position carried explicitly by the `.vue` compiler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceLocation {
    pub file: &'static str,
    pub line: u32,
    pub column: u32,
}

impl SourceLocation {
    pub const fn new(file: &'static str, line: u32, column: u32) -> Self {
        Self { file, line, column }
    }
}

impl std::fmt::Display for SourceLocation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}:{}:{}", self.file, self.line, self.column)
    }
}

/// Compiler-provided source metadata. Field names are the setter names;
/// positions use one-based lines and columns. No source file is read at runtime.
#[doc(hidden)]
#[derive(Debug)]
pub struct ViewSource {
    pub element: SourceLocation,
    pub fields: &'static [(&'static str, SourceLocation)],
}

/// Type-erased node bindings, owned by the [`AppContext`].
pub(crate) trait NodePatch: Send {
    /// Apply the bindings to a staged copy of the node's view and project it
    /// into `mutations`. `None` when nothing changed.
    fn stage(
        &mut self,
        cx: &AppContext,
        id: StableNodeId,
        mutations: &mut MutationQueue,
    ) -> Result<Option<Box<dyn Any + Send>>, FrameworkError>;

    fn fields(&self) -> Vec<(&'static str, &'static Location<'static>)>;
}

impl<C: ComponentView> NodePatch for NodeBindings<C> {
    fn stage(
        &mut self,
        cx: &AppContext,
        id: StableNodeId,
        mutations: &mut MutationQueue,
    ) -> Result<Option<Box<dyn Any + Send>>, FrameworkError> {
        // Field-level check first: a re-run that reproduces the node's
        // values copies and projects nothing.
        let current = crate::framework::bound_view::<C>(cx, id)?;
        let changed = self.evaluate(&current);
        // The classes may give another responsive rule while the layout
        // they compose stays: it goes out in this batch either way.
        if let Some(responsive) = &mut self.responsive {
            responsive.send(id, mutations);
        }
        if !changed && !C::ALWAYS_REPROJECT {
            self.discard();
            return Ok(None);
        }
        crate::framework::stage_bound_node::<C>(cx, id, mutations, |staged| self.write(staged))
    }

    fn fields(&self) -> Vec<(&'static str, &'static Location<'static>)> {
        self.composed_style
            .iter()
            .map(|binding| (binding.field, binding.site))
            .chain(
                self.direct
                    .iter()
                    .map(|binding| (binding.field, binding.site)),
            )
            .chain(
                self.dynamic
                    .iter()
                    .map(|binding| (binding.field, binding.site)),
            )
            .collect()
    }
}

/// A binding kept at a node that needs the context to apply: a keyed list
/// or conditional block rebuilding part of its container, a teleport placing
/// its content, a node named by another ([`El::labelled_by`]) or scoped to a
/// locale that moves ([`El::locale`]). The context keeps one per node.
pub trait StructuralBinding: Send {
    fn update(
        &mut self,
        cx: &mut AppContext,
        container: StableNodeId,
        effect: EffectKey,
    ) -> Result<(), FrameworkError>;
}

/// One direct entry in a host container's or fragment's child slot list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotItem {
    Node(StableNodeId),
    Fragment(FragmentId),
}

/// A reactive control-flow binding (`each`, `when`, `dynamic`, `teleport`)
/// tracked by its [`FragmentId`] rather than requiring a wrapper node.
pub(crate) trait FragmentBinding: Send {
    fn update(
        &mut self,
        cx: &mut AppContext,
        frag: FragmentId,
        effect: EffectKey,
    ) -> Result<(), FrameworkError>;

    /// Live nodes owned by this fragment currently placed outside its host
    /// (for example a KeepAlive holder or teleported roots).
    fn collect_external_nodes(&self, _cx: &AppContext, _out: &mut Vec<StableNodeId>) {}

    /// Current teleport target when this fragment's content sits away from its
    /// declaration host.
    fn placed_target(&self) -> Option<StableNodeId> {
        None
    }

    /// Clear a recorded teleport target after rescuing content back to its
    /// declaration host.
    fn clear_placed_target(&mut self) {}

    /// Dispose owned inner scopes and gather live nodes during unmount / branch
    /// removal. `visible_nodes` may play leave transitions; `immediate_despawn`
    /// is always despawned immediately.
    fn teardown(
        &mut self,
        cx: &mut AppContext,
        visible_nodes: &mut Vec<StableNodeId>,
        immediate_despawn: &mut Vec<StableNodeId>,
    );

    /// Dispose owned inner scopes and nested fragments when the host has already
    /// been despawned (`forget_reactive`).
    fn forget(&mut self, cx: &mut AppContext);
}

/// One installed fragment declaration produced while building a view.
pub(crate) struct FragmentDecl {
    pub(crate) id: FragmentId,
    pub(crate) host: StableNodeId,
    pub(crate) parent: Option<FragmentId>,
    pub(crate) boxed: bool,
    pub(crate) effect: EffectKey,
    pub(crate) items: Vec<SlotItem>,
    pub(crate) binding: Box<dyn FragmentBinding>,
}

/// A node as the view layer sees it, for devtools: the built-in control it
/// is and each bindable field with its value, where the element was
/// declared and where each bound field's binding was.
#[derive(Debug, Clone, PartialEq)]
pub struct Inspection {
    pub node: StableNodeId,
    /// The control table's tag (`"Button"`); `None` for other components.
    pub control: Option<&'static str>,
    pub fields: Vec<InspectedField>,
    /// Where the element was declared, for a node with bindings.
    pub element: Option<&'static Location<'static>>,
    /// Original source position, when supplied by a compiler.
    pub source_element: Option<SourceLocation>,
    /// Why layout last reached the node, or why it waits for the next pass.
    pub layout: Option<LayoutCause>,
    /// What Dynamic Layout knows of the node: the elasticity its parent last
    /// read, and what its line last assigned it (Issue #208).
    pub dynamic: Option<DynamicInspection>,
    /// The node's layout identity, context and participation.
    pub layout_node: Option<LayoutNodeInspection>,
}

/// The envelope a node's parent last read and what its line last assigned
/// it.
#[derive(Debug, Clone, PartialEq)]
pub struct DynamicInspection {
    /// Bumped only when the segments themselves changed.
    pub generation: u64,
    pub segments: Vec<nana_ui_core::dynamic_layout::AdjustmentSegment>,
    pub applied: Option<AppliedInspection>,
}

/// What a line assigned a node, and the part its padding closed up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppliedInspection {
    pub inline: bool,
    pub amount: nana_ui_core::dynamic_layout::LayoutUnits,
    pub padding: nana_ui_core::dynamic_layout::LayoutUnits,
}

/// The layout view of a node (Issue #197) with the intrinsic generation
/// layout holds for its content.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutNodeInspection {
    pub view: crate::LayoutNode,
    /// `None` until layout measured the node's content.
    pub metrics_generation: Option<u64>,
}

/// Why layout reached a node: the typed cause the mutation authority
/// queued, or the merged cause the last pass's frontier admitted it with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayoutCause {
    /// `reason` and `changed_inputs` say why the node was marked, `kind`
    /// which stages it runs, `affected_axes` which dependencies the frontier
    /// follows from it.
    pub invalidation: nana_ui_core::LayoutInvalidation,
    /// Queued and not laid out yet.
    pub pending: bool,
    /// A mutation queued this node itself, rather than a dependency edge of
    /// another node reaching it.
    pub seed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InspectedField {
    pub name: &'static str,
    /// `Debug` of the value.
    pub value: String,
    /// Where the binding that drives it was declared; an edit is replaced
    /// the next time that binding runs.
    pub bound_at: Option<&'static Location<'static>>,
    pub source_bound_at: Option<SourceLocation>,
}

pub(crate) type SharedElementCompleteFn =
    Box<dyn FnOnce(StableNodeId, crate::AnimationEventKind) + Send>;

pub(crate) struct SharedElementDecl {
    pub(crate) id: StableNodeId,
    pub(crate) key: nana_ui_core::SharedElementKey,
    pub(crate) transition: Option<nana_ui_core::SharedElementTransition>,
    pub(crate) on_complete: Option<SharedElementCompleteFn>,
}

/// What a build leaves for the [`AppContext`] to own once it commits.
#[derive(Default)]
pub struct ViewParts {
    pub(crate) nodes: Vec<(
        StableNodeId,
        EffectKey,
        Box<dyn NodePatch>,
        Option<&'static ViewSource>,
    )>,
    pub structural: Vec<(StableNodeId, EffectKey, Box<dyn StructuralBinding>)>,
    pub(crate) fragments: Vec<FragmentDecl>,
    pub(crate) host_slots: Vec<(StableNodeId, Vec<SlotItem>)>,
    /// Scopes disposed when the node leaves the world.
    pub(crate) anchors: Vec<(StableNodeId, ScopeKey)>,
    pub(crate) implicit: Vec<(StableNodeId, Box<[super::Implicit]>)>,
    /// Nodes that slide when layout moves them ([`El::moves`]).
    pub(crate) moves: Vec<(StableNodeId, std::time::Duration)>,
    /// Nodes participating in cross-node shared-element hero morphs.
    pub(crate) shared_elements: Vec<SharedElementDecl>,
    pub(crate) interactive: Vec<(StableNodeId, super::style::InteractiveStyleBinding)>,
    pub(crate) motion: Vec<(StableNodeId, super::style::MotionBinding)>,
    /// `@media`-guarded style composition signals created during this build.
    pub(crate) media_signals: Vec<Signal<nana_ui_core::MediaEnv>>,
    /// Stylesheets carrying `@font-face` rules mounted during this build.
    pub(crate) font_face_sheets: Vec<&'static super::style::Sheet>,
    /// Composites to assemble once built (their `slot_assembler`, or their
    /// `assembler`, which otherwise runs only after a write), each after
    /// its slots and its children.
    pub(crate) assemble: Vec<(StableNodeId, TypeId)>,
}

#[derive(Default)]
struct Level {
    next_auto: usize,
    roots: Vec<StableNodeId>,
    slots: Vec<SlotItem>,
    /// The concrete host node whose children belong to this level (`None` for
    /// detached slots and document-root / detached mounts).
    host: Option<StableNodeId>,
    parent_fragment: Option<FragmentId>,
    has_fragments: bool,
    /// The key each root was declared with, beside `roots`; `None` for a
    /// positional one. A slot's roots take it under the node that adopts
    /// them.
    declared: Vec<Option<Cow<'static, str>>>,
    /// A slot's level: its roots are left for the composite to place.
    detached: bool,
}

enum ViewTask {
    Build(AnyView),
    LeaveEl {
        id: StableNodeId,
        type_id: TypeId,
        assemble: bool,
        pending: Option<Cow<'static, str>>,
        nested_ui: bool,
    },
    ClearPendingKey,
}

pub struct ViewState {
    pub tag: u64,
    levels: Vec<Level>,
    pub parts: ViewParts,
    /// A [`keyed`] key waiting for the next unkeyed root at this level.
    pending_key: Option<Cow<'static, str>>,
    /// Where a detached build's roots are keyed: the container a structural
    /// view places them in afterwards.
    pub(crate) root_keys: Option<RootKeys>,
    tasks: Vec<ViewTask>,
    trampoline_active: bool,
}

/// [`ViewState::root_keys`]: a structural view building roots for a
/// container that already exists keys them under it, as the roots it built
/// at mount were.
#[derive(Clone, Copy)]
pub(crate) struct RootKeys {
    pub(crate) container: StableNodeId,
    /// Positional roots too. A branch replaces the roots before it, so its
    /// positional keys are the ones they had; rows join others, whose
    /// positional keys are counted from another build, so only a declared
    /// key names a row.
    pub(crate) positional: bool,
}

impl ViewState {
    pub(crate) fn new_in(
        tag: u64,
        host: Option<StableNodeId>,
        parent_fragment: Option<FragmentId>,
    ) -> Self {
        Self {
            tag,
            levels: vec![Level {
                host,
                parent_fragment,
                ..Level::default()
            }],
            parts: ViewParts::default(),
            pending_key: None,
            root_keys: None,
            tasks: Vec::new(),
            trampoline_active: false,
        }
    }
}

/// Lowers views into a [`UiBuilder`] batch. Views reach it only through
/// [`IntoView`].
pub struct ViewBuilder<'u, 'a, 's> {
    pub ui: &'u mut UiBuilder<'a>,
    pub st: &'s mut ViewState,
}

impl<'a> ViewBuilder<'_, 'a, '_> {
    fn level(&mut self) -> &mut Level {
        self.st.levels.last_mut().expect("view builder has a level")
    }

    /// Position is identity for undeclared keys: static structure is built
    /// once, so the n-th child stays the n-th child. Transparent fragment
    /// levels advance the nearest enclosing non-fragment container level so
    /// siblings before, inside, and after a boxless fragment do not collide
    /// on `#v0`.
    pub(crate) fn auto_key(&mut self) -> crate::framework::AssemblyKey {
        let level_idx = self
            .st
            .levels
            .iter()
            .rposition(|level| level.parent_fragment.is_none())
            .unwrap_or(0);
        let level = &mut self.st.levels[level_idx];
        let index = level.next_auto;
        level.next_auto += 1;
        crate::framework::AssemblyKey::auto_view(index)
    }

    /// Create `component` as a root of this level: keyed under the current
    /// parent, or, in a slot, detached for the composite that places it. A
    /// component's key ([`keyed`]) names its root over the root's own.
    #[doc(hidden)]
    pub fn place<C: ComponentView>(
        &mut self,
        key: Option<Cow<'static, str>>,
        component: C,
    ) -> Entity<C> {
        let declared = self.st.pending_key.take().or(key);
        let entity = if self.level().detached {
            self.ui.detached(component)
        } else {
            let key = match &declared {
                Some(key) => crate::framework::AssemblyKey::from(key.as_ref()),
                None => self.auto_key(),
            };
            let root_key = self
                .st
                .root_keys
                .filter(|keys| self.ui.at_root_level() && (keys.positional || declared.is_some()))
                .map(|keys| (keys.container, key.clone()));
            let entity = self.ui.child(key, component);
            if let Some((container, key)) = root_key {
                self.ui.key_parked_root(container, key, entity.stable_id());
            }
            entity
        };
        if entity.stable_id() != UNBUILT {
            let id = entity.stable_id();
            let level = self.level();
            level.roots.push(id);
            level.slots.push(SlotItem::Node(id));
            level.declared.push(declared);
        }
        entity
    }

    #[inline(never)]
    pub(crate) fn nest_dyn(
        &mut self,
        parent: StableNodeId,
        f: &mut dyn FnMut(&mut ViewBuilder<'_, 'a, '_>),
    ) {
        // A pending key names a root at this level, never a child.
        let pending = self.st.pending_key.take();
        self.st.levels.push(Level {
            host: Some(parent),
            ..Level::default()
        });
        let st = &mut *self.st;
        let ui = &mut *self.ui;
        ui.nest_dyn(parent, &mut |ui| f(&mut ViewBuilder { ui, st }));
        if let Some(level) = self.st.levels.pop()
            && level.has_fragments
        {
            self.st.parts.host_slots.push((parent, level.slots));
        }
        self.st.pending_key = pending;
    }

    pub(crate) fn fragment_host(&self) -> Option<StableNodeId> {
        let level = self.st.levels.last()?;
        if level.detached { None } else { level.host }
    }

    pub(crate) fn parent_fragment(&self) -> Option<FragmentId> {
        self.st
            .levels
            .last()
            .and_then(|level| level.parent_fragment)
    }

    pub(crate) fn record_fragment(&mut self, frag: FragmentId) {
        let level = self.level();
        level.slots.push(SlotItem::Fragment(frag));
        level.has_fragments = true;
    }

    /// Build a fragment's direct content in a transparent level sharing `host`
    /// with the enclosing level, returning the direct [`SlotItem`]s produced.
    #[inline(never)]
    pub(crate) fn build_fragment_slots(
        &mut self,
        host: StableNodeId,
        frag: FragmentId,
        f: &mut dyn FnMut(&mut ViewBuilder<'_, 'a, '_>),
    ) -> Vec<SlotItem> {
        let detached = self.level().detached;
        let pending = self.st.pending_key.take();
        self.st.levels.push(Level {
            host: Some(host),
            parent_fragment: Some(frag),
            detached,
            ..Level::default()
        });
        f(self);
        let level = self.st.levels.pop().expect("fragment level pushed above");
        self.st.pending_key = pending;
        if let Some(parent) = self.st.levels.last_mut() {
            parent.roots.extend(level.roots);
            parent.declared.extend(level.declared);
        }
        level.slots
    }

    fn should_defer(&self) -> bool {
        self.st.trampoline_active
    }

    fn push_build_any(&mut self, view: AnyView) {
        self.st.tasks.push(ViewTask::Build(view));
    }

    fn push_clear_pending_key(&mut self) {
        self.st.tasks.push(ViewTask::ClearPendingKey);
    }

    fn run_trampoline(&mut self, root: impl IntoView) {
        let was_active = self.st.trampoline_active;
        let floor = self.st.tasks.len();
        self.st.trampoline_active = true;
        root.build(self);
        while self.st.tasks.len() > floor {
            match self.st.tasks.pop().expect("tasks len checked above") {
                ViewTask::Build(view) => view.build(self),
                ViewTask::LeaveEl {
                    id,
                    type_id,
                    assemble,
                    pending,
                    nested_ui,
                } => {
                    self.ui.leave_nest(nested_ui);
                    if let Some(level) = self.st.levels.pop()
                        && level.has_fragments
                    {
                        self.st.parts.host_slots.push((id, level.slots));
                    }
                    self.st.pending_key = pending;
                    if assemble {
                        self.st.parts.assemble.push((id, type_id));
                    }
                }
                ViewTask::ClearPendingKey => {
                    self.st.pending_key = None;
                }
            }
        }
        self.st.trampoline_active = was_active;
    }

    /// Build `view` at the current level and return both its concrete roots and
    /// direct [`SlotItem`]s.
    pub(crate) fn build_collect_slots(
        &mut self,
        view: impl IntoView,
    ) -> (Vec<StableNodeId>, Vec<SlotItem>) {
        let r_start = self.level().roots.len();
        let s_start = self.level().slots.len();
        self.run_trampoline(view);
        let level = self.level();
        (
            level.roots[r_start..].to_vec(),
            level.slots[s_start..].to_vec(),
        )
    }

    pub(crate) fn take_top_slots_if_fragments(&mut self) -> Option<Vec<SlotItem>> {
        let level = self.st.levels.first_mut()?;
        level
            .has_fragments
            .then(|| std::mem::take(&mut level.slots))
    }

    /// Build `view` without placing its roots, for a slot: its roots, each
    /// with the key it was declared with.
    fn build_slot(
        &mut self,
        view: impl IntoView,
    ) -> Vec<(StableNodeId, Option<Cow<'static, str>>)> {
        let pending = self.st.pending_key.take();
        self.st.levels.push(Level {
            detached: true,
            ..Level::default()
        });
        self.run_trampoline(view);
        let roots = self
            .st
            .levels
            .pop()
            .map(|level| level.roots.into_iter().zip(level.declared).collect());
        self.st.pending_key = pending;
        roots.unwrap_or_default()
    }
}

/// Something that lowers into retained nodes: an element, a tuple of views,
/// a keyed list, a conditional block.
pub trait IntoView: Sized + 'static {
    #[doc(hidden)]
    fn build(self, vb: &mut ViewBuilder<'_, '_, '_>);

    /// Erase the type, e.g. to return different views from one branch.
    fn into_any(self) -> AnyView {
        AnyView(Some(Box::new(move |vb: &mut ViewBuilder<'_, '_, '_>| {
            self.build(vb)
        })))
    }
}

trait AnyViewFn: 'static {
    fn call(self: Box<Self>, vb: &mut ViewBuilder<'_, '_, '_>);
}

impl<F> AnyViewFn for F
where
    F: for<'u, 'a, 's> FnOnce(&mut ViewBuilder<'u, 'a, 's>) + 'static,
{
    fn call(self: Box<Self>, vb: &mut ViewBuilder<'_, '_, '_>) {
        (*self)(vb)
    }
}

/// A type-erased view.
pub struct AnyView(Option<Box<dyn AnyViewFn>>);

impl Drop for AnyView {
    fn drop(&mut self) {
        let Some(first) = self.0.take() else {
            return;
        };
        thread_local! {
            static DROP_QUEUE: std::cell::RefCell<Option<Vec<Box<dyn AnyViewFn>>>> =
                const { std::cell::RefCell::new(None) };
        }
        let top_first = DROP_QUEUE.with(|q| {
            let mut q = q.borrow_mut();
            if let Some(queue) = q.as_mut() {
                queue.push(first);
                None
            } else {
                *q = Some(Vec::new());
                Some(first)
            }
        });
        let Some(first) = top_first else {
            return;
        };
        struct ResetQueue;
        impl Drop for ResetQueue {
            fn drop(&mut self) {
                DROP_QUEUE.with(|q| {
                    *q.borrow_mut() = None;
                });
            }
        }
        let _reset = ResetQueue;
        drop(first);
        loop {
            let next = DROP_QUEUE.with(|q| q.borrow_mut().as_mut().and_then(Vec::pop));
            let Some(item) = next else {
                break;
            };
            drop(item);
        }
    }
}

impl IntoView for AnyView {
    fn build(mut self, vb: &mut ViewBuilder<'_, '_, '_>) {
        if let Some(inner) = self.0.take() {
            inner.call(vb);
        }
    }

    fn into_any(self) -> AnyView {
        self
    }
}

impl IntoView for () {
    fn build(self, _: &mut ViewBuilder<'_, '_, '_>) {}
}

impl<V: IntoView> IntoView for Option<V> {
    fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
        if let Some(view) = self {
            if vb.should_defer() {
                vb.push_build_any(view.into_any());
                return;
            }
            view.build(vb);
        }
    }
}

impl<V: IntoView> IntoView for Vec<V> {
    fn build(mut self, vb: &mut ViewBuilder<'_, '_, '_>) {
        if vb.should_defer() {
            while let Some(view) = self.pop() {
                vb.push_build_any(view.into_any());
            }
            return;
        }
        for view in self {
            view.build(vb);
        }
    }
}

macro_rules! push_rev {
    ($vb:expr, $last:ident) => {
        $vb.push_build_any($last.into_any());
    };
    ($vb:expr, $first:ident, $($rest:ident),+) => {
        push_rev!($vb, $($rest),+);
        $vb.push_build_any($first.into_any());
    };
}

macro_rules! tuple_views {
    ($($name:ident),+) => {
        impl<$($name: IntoView),+> IntoView for ($($name,)+) {
            #[allow(non_snake_case)]
            fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
                let ($($name,)+) = self;
                if vb.should_defer() {
                    push_rev!(vb, $($name),+);
                    return;
                }
                $($name.build(vb);)+
            }
        }
    };
}

tuple_views!(A);
tuple_views!(A, B);
tuple_views!(A, B, C);
tuple_views!(A, B, C, D);
tuple_views!(A, B, C, D, E);
tuple_views!(A, B, C, D, E, F);
tuple_views!(A, B, C, D, E, F, G);
tuple_views!(A, B, C, D, E, F, G, H);
tuple_views!(A, B, C, D, E, F, G, H, I);
tuple_views!(A, B, C, D, E, F, G, H, I, J);
tuple_views!(A, B, C, D, E, F, G, H, I, J, K);
tuple_views!(A, B, C, D, E, F, G, H, I, J, K, L);

/// A view and the refs its mount hands back resolved: the closure given to
/// [`AppContext::mount_view_root`] (and the other mounts) may return
/// `with_refs(tree, (label, ok))`, and the mount then returns the
/// [`MountedView`](crate::MountedView) with `(Entity<Text>, Entity<Button>)`.
pub struct WithRefs<V, R> {
    view: V,
    refs: R,
}

/// See [`WithRefs`]. Make the refs inside the closure: they are signals, and
/// there they belong to the mount.
pub fn with_refs<V: IntoView, R: Refs>(view: V, refs: R) -> WithRefs<V, R> {
    WithRefs { view, refs }
}

/// Refs a mount resolves once the tree is built: an [`EntityRef<C>`] becomes
/// its `Entity<C>`, a [`NodeRef`] its node id, and tuples, arrays and `Vec`s
/// of them the same shape of results. `None` when an element was not built
/// (one under a `when` that did not hold).
pub trait Refs {
    type Resolved;
    fn resolve(self) -> Option<Self::Resolved>;
}

impl<C: View> Refs for EntityRef<C> {
    type Resolved = Entity<C>;
    fn resolve(self) -> Option<Entity<C>> {
        self.get()
    }
}

impl Refs for NodeRef {
    type Resolved = StableNodeId;
    fn resolve(self) -> Option<StableNodeId> {
        self.get_untracked()
    }
}

impl Refs for () {
    type Resolved = ();
    fn resolve(self) -> Option<()> {
        Some(())
    }
}

impl<R: Refs, const N: usize> Refs for [R; N] {
    type Resolved = [R::Resolved; N];
    fn resolve(self) -> Option<Self::Resolved> {
        let resolved: Vec<_> = self.into_iter().map(Refs::resolve).collect::<Option<_>>()?;
        resolved.try_into().ok()
    }
}

impl<R: Refs> Refs for Vec<R> {
    type Resolved = Vec<R::Resolved>;
    fn resolve(self) -> Option<Self::Resolved> {
        self.into_iter().map(Refs::resolve).collect()
    }
}

macro_rules! tuple_refs {
    ($($name:ident),+) => {
        impl<$($name: Refs),+> Refs for ($($name,)+) {
            type Resolved = ($($name::Resolved,)+);
            #[allow(non_snake_case)]
            fn resolve(self) -> Option<Self::Resolved> {
                let ($($name,)+) = self;
                Some(($($name.resolve()?,)+))
            }
        }
    };
}

tuple_refs!(A);
tuple_refs!(A, B);
tuple_refs!(A, B, C);
tuple_refs!(A, B, C, D);
tuple_refs!(A, B, C, D, E);
tuple_refs!(A, B, C, D, E, F);
tuple_refs!(A, B, C, D, E, F, G);
tuple_refs!(A, B, C, D, E, F, G, H);

/// What a mount's closure returns: a view (the mount returns a
/// [`MountedView`](crate::MountedView)), or [`with_refs`] (it returns the
/// mounted view and the resolved refs).
pub trait Mount {
    #[doc(hidden)]
    type View: IntoView;
    #[doc(hidden)]
    type Refs: Refs;
    #[doc(hidden)]
    type Output;
    #[doc(hidden)]
    fn split(self) -> (Self::View, Self::Refs);
    #[doc(hidden)]
    fn finish(mounted: crate::MountedView, refs: <Self::Refs as Refs>::Resolved) -> Self::Output;
}

impl<V: IntoView> Mount for V {
    type View = V;
    type Refs = ();
    type Output = crate::MountedView;
    fn split(self) -> (V, ()) {
        (self, ())
    }
    fn finish(mounted: crate::MountedView, _: ()) -> crate::MountedView {
        mounted
    }
}

impl<V: IntoView, R: Refs> Mount for WithRefs<V, R> {
    type View = V;
    type Refs = R;
    type Output = (crate::MountedView, R::Resolved);
    fn split(self) -> (V, R) {
        (self.view, self.refs)
    }
    fn finish(mounted: crate::MountedView, refs: R::Resolved) -> Self::Output {
        (mounted, refs)
    }
}

/// The children [`El::with`] collects.
pub struct Children(Vec<AnyView>);

impl Children {
    /// Add `view` after the children added so far.
    pub fn add(&mut self, view: impl IntoView) -> &mut Self {
        self.0.push(view.into_any());
        self
    }
}

/// A view built where it is written but placed nowhere: its roots stay
/// parked, for something else to place later (a composite that takes the
/// node by id, `reconcile_children`, a later `append_child`). Get their ids
/// with [`EntityRef`]s. Nodes nothing places stay parked until the document
/// goes, and unmounting the view does not remove them.
pub fn detached<V: IntoView>(view: V) -> Detached<V> {
    Detached(view)
}

/// See [`detached`].
pub struct Detached<V>(V);

impl<V: IntoView> IntoView for Detached<V> {
    fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
        vb.build_slot(self.0);
    }
}

/// A view whose first root takes `key`: a key on a component, as Vue puts
/// it on the component's root element.
pub struct Keyed<V> {
    key: Cow<'static, str>,
    view: V,
}

/// Name the first root `view` builds among its siblings.
pub fn keyed<V: IntoView>(key: impl Into<Cow<'static, str>>, view: V) -> Keyed<V> {
    Keyed {
        key: key.into(),
        view,
    }
}

impl<V: IntoView> IntoView for Keyed<V> {
    fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
        if vb.should_defer() {
            vb.push_clear_pending_key();
            vb.st.pending_key = Some(self.key);
            vb.push_build_any(self.view.into_any());
            return;
        }
        vb.st.pending_key = Some(self.key);
        self.view.build(vb);
        vb.st.pending_key = None;
    }
}

/// What an element installs once it is built: a handler, erased where it
/// was declared, or a declaration beside the tree.
enum EventInstall<C: ComponentView> {
    On(crate::framework::ErasedOn),
    After(Box<dyn FnOnce(&mut UiBuilder<'_>, Entity<C>)>),
}

/// A view handed to a component by the id of its root ([`El::slot`]).
struct Slot<C> {
    view: AnyView,
    write: Box<dyn FnOnce(C, StableNodeId) -> C>,
    child: bool,
}

/// The node an element was built as ([`El::node_ref`]); `None` until then.
pub type NodeRef = Signal<Option<StableNodeId>>;

/// A [`NodeRef`] owned by the current scope.
#[track_caller]
pub fn node_ref() -> NodeRef {
    super::signal(None)
}

/// The entity an element of type `C` was built as ([`El::entity_ref`]): a
/// typed [`NodeRef`], for code that updates the node by hand afterwards.
pub struct EntityRef<C> {
    node: NodeRef,
    _type: std::marker::PhantomData<fn() -> C>,
}

impl<C> Clone for EntityRef<C> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<C> Copy for EntityRef<C> {}

/// An [`EntityRef`] owned by the current scope.
#[track_caller]
pub fn entity_ref<C: ComponentView>() -> EntityRef<C> {
    EntityRef {
        node: node_ref(),
        _type: std::marker::PhantomData,
    }
}

impl<C: View> EntityRef<C> {
    /// The entity, once the element is built; `None` before. Not tracked:
    /// reading it binds nothing.
    pub fn get(&self) -> Option<Entity<C>> {
        self.node.get_untracked().map(Entity::from_stable_id)
    }

    /// The same reference untyped, for what takes a [`NodeRef`] (a
    /// teleport target).
    pub fn node_ref(&self) -> NodeRef {
        self.node
    }
}

impl<C: 'static> IntoProp<Option<StableNodeId>> for EntityRef<C> {
    fn bind_field<Target: 'static, W: FieldWrite<Target, Option<StableNodeId>> + 'static>(
        self,
        target: &mut Target,
        bindings: &mut NodeBindings<Target>,
        site: &'static Location<'static>,
    ) {
        self.node.bind_field::<Target, W>(target, bindings, site);
    }

    fn into_source(self) -> super::prop::PropSource<Option<StableNodeId>> {
        self.node.into_source()
    }
}

struct SharedElementBinding {
    key: Option<nana_ui_core::SharedElementKey>,
    transition: Option<nana_ui_core::SharedElementTransition>,
    on_complete: Option<SharedElementCompleteFn>,
}

/// One component node with its constant fields, bindings, event handlers
/// and children.
pub struct El<C: ComponentView, K = ()> {
    component: C,
    key: Option<Cow<'static, str>>,
    /// Every [`NodeRef`] (an [`EntityRef`]'s among them) to record the node
    /// in once it is built.
    node_refs: Vec<NodeRef>,
    /// The node whose text names this one ([`Self::labelled_by`]); boxed,
    /// as most elements have none.
    labelled_by: Option<Box<super::prop::PropSource<Option<StableNodeId>>>>,
    /// The locale this node's subtree resolves in ([`Self::locale`]);
    /// boxed, as most elements have none.
    locale: Option<Box<super::prop::PropSource<Option<crate::Locale>>>>,
    /// Explicit `aria-selected` override ([`Self::aria_selected`]); boxed, as
    /// most elements have none.
    aria_selected: Option<Box<super::prop::PropSource<Option<bool>>>>,
    /// Why it cannot be used ([`Self::disabled_reason`]); boxed, as few
    /// elements say.
    disabled_reason: Option<Box<super::prop::PropSource<Arc<str>>>>,
    /// Explicit native hit-test behavior ([`Self::hit_test`]); boxed, as
    /// most elements use `HitTestBehavior::Auto`.
    hit_test: Option<Box<super::prop::PropSource<nana_ui_core::HitTestBehavior>>>,
    bindings: NodeBindings<C>,
    events: Vec<EventInstall<C>>,
    /// Properties that animate to their new value when a binding changes
    /// them (CSS `transition`).
    implicit: Vec<super::Implicit>,
    /// Slide when layout moves the node ([`El::moves`]).
    moves: Option<std::time::Duration>,
    /// Cross-node shared-element hero key & policy ([`El::shared_element`]).
    shared_element: Option<Box<SharedElementBinding>>,
    slots: Vec<Slot<C>>,
    classes: Option<super::style::Classes<C>>,
    /// Stylesheets attached explicitly via [`El::sheet`] (e.g. for `@font-face`).
    sheets: Vec<&'static super::style::Sheet>,
    /// Layer 2 author inline overrides (`.css(css!{...})` and static Rust
    /// layout/paint builder overrides); boxed so simple elements pay 0 allocs.
    inline_styles: Option<Box<super::style::InlineStyles<C>>>,
    /// Boxed, so an element is the same size whatever it holds: a static
    /// tree is a value, and holding its children inline made each
    /// element as large as its subtree (a settings page, some 70 KB),
    /// copied by every builder method and every frame that builds it.
    children: Box<K>,
    site: &'static Location<'static>,
    source: Option<&'static ViewSource>,
}

/// Any component as an element. Bind fields with [`El::bind`] or
/// [`El::prop`], listen with [`El::on`].
#[track_caller]
pub fn widget<C: ComponentView>(component: C) -> El<C> {
    El {
        component,
        key: None,
        node_refs: Vec::new(),
        labelled_by: None,
        locale: None,
        aria_selected: None,
        disabled_reason: None,
        hit_test: None,
        bindings: NodeBindings::default(),
        events: Vec::new(),
        implicit: Vec::new(),
        moves: None,
        shared_element: None,
        slots: Vec::new(),
        classes: None,
        sheets: Vec::new(),
        inline_styles: None,
        children: Box::new(()),
        site: Location::caller(),
        source: None,
    }
}

impl<C: ComponentView, K> El<C, K> {
    /// Name this node among its siblings, for [`AppContext::resolve_assembly_path`].
    /// Undeclared keys are positional.
    pub fn key(mut self, key: impl Into<Cow<'static, str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Record this node's id in `node_ref` once it is built (Vue's template
    /// `ref`), for [`on_mount`](super::on_mount) and event handlers. An
    /// element can fill several: each `node_ref` / [`Self::entity_ref`] it is
    /// given gets the node.
    pub fn node_ref(mut self, node_ref: NodeRef) -> Self {
        self.node_refs.push(node_ref);
        self
    }

    /// Where the element was declared, for traces: the structural view's
    /// site for the container it builds.
    pub(crate) fn declared_at(mut self, site: &'static Location<'static>) -> Self {
        self.site = site;
        self
    }

    /// Attach the originating `.vue` template position to this node and its
    /// bindings. This is emitted only by the SFC compiler.
    #[doc(hidden)]
    pub fn source_site(mut self, source: &'static ViewSource) -> Self {
        self.source = Some(source);
        self
    }

    pub(crate) fn map_component(mut self, f: impl FnOnce(C) -> C) -> Self {
        self.component = f(self.component);
        self
    }

    pub(crate) fn classes_mut(&mut self) -> &mut Option<super::style::Classes<C>> {
        &mut self.classes
    }

    pub(crate) fn inline_styles_mut(&mut self) -> &mut Option<Box<super::style::InlineStyles<C>>> {
        &mut self.inline_styles
    }

    pub(crate) fn parts_mut(&mut self) -> (&mut C, &mut NodeBindings<C>) {
        (&mut self.component, &mut self.bindings)
    }

    /// Expose this element's interactive pseudo-states (`mask` of
    /// `PSEUDO_HOVER | PSEUDO_ACTIVE | PSEUDO_FOCUS | PSEUDO_FOCUS_VISIBLE | PSEUDO_SELECTED`)
    /// through `handle` so compiled descendant rules (`.card:hover .icon`,
    /// `.item:active .label`) react without a runtime DOM selector engine.
    pub fn track_interactive_state(
        mut self,
        handle: super::style::InteractiveStateHandle,
        mask: u8,
    ) -> Self {
        if mask != 0 {
            super::style::InteractiveStyleBinding::add_observer(
                &mut self.bindings.interactive,
                mask,
                handle.signal(),
            );
        }
        self
    }

    /// Attach a compiled [`super::Sheet`] to this element so any `@font-face`
    /// declarations it carries are registered on [`crate::UiWorld`] when mounted.
    pub fn sheet(mut self, sheet: &'static super::style::Sheet) -> Self {
        if sheet.has_font_faces()
            && !self
                .sheets
                .iter()
                .any(|existing| std::ptr::eq(*existing, sheet))
        {
            self.sheets.push(sheet);
        }
        self
    }

    /// Drive one field through a [`FieldWrite`].
    #[track_caller]
    pub fn prop<T: 'static, W: FieldWrite<C, T> + 'static>(
        mut self,
        value: impl IntoProp<T>,
    ) -> Self {
        value.bind_field::<C, W>(&mut self.component, &mut self.bindings, Location::caller());
        self
    }

    /// Re-run `f` on the component whenever a signal it reads changes.
    #[track_caller]
    pub fn bind(mut self, f: impl FnMut(&mut C) + Send + 'static) -> Self {
        self.bindings.dynamic.push(DynBinding {
            prop: Box::new(BindProp(f)),
            field: "bind",
            site: Location::caller(),
        });
        self
    }

    /// Run `f` for every `E` this node emits.
    pub fn on<E: Send + 'static>(mut self, mut f: impl FnMut(&E) + Send + 'static) -> Self {
        self.events
            .push(EventInstall::On(crate::framework::ErasedOn::new(
                move |_: &mut C, event: &E, _: &mut ViewContext<'_, C>| f(event),
            )));
        self
    }

    /// Like [`Self::on`], with the component and its context: to change
    /// the component in place, emit an event, or send the application's
    /// program a message (`cx.dispatch_program(..)`).
    pub fn on_cx<E: Send + 'static>(
        mut self,
        f: impl FnMut(&mut C, &E, &mut ViewContext<'_, C>) + Send + 'static,
    ) -> Self {
        self.events
            .push(EventInstall::On(crate::framework::ErasedOn::new(f)));
        self
    }

    /// Make this element a [`RovingFocusGroup`](crate::RovingFocusGroup):
    /// the arrows along its orientation, Home and End move focus among the
    /// focusable items under it, and an arrow past an end of a group that
    /// does not wrap emits [`RovingFocusEdge`](crate::RovingFocusEdge) on it
    /// (listen with [`Self::on`]). Set when the element is built.
    pub fn roving_focus(mut self, group: crate::RovingFocusGroup) -> Self {
        self.events
            .push(EventInstall::After(Box::new(move |ui, entity| {
                ui.after_commit(entity, move |cx, entity| {
                    cx.set_roving_focus_group(entity, Some(group))
                });
            })));
        self
    }

    /// Keep focus that comes back from an overlay opened inside this element
    /// within it; see
    /// [`AppContext::set_focus_return_region`](crate::AppContext::set_focus_return_region).
    /// Set when the element is built.
    pub fn focus_return_region(mut self) -> Self {
        self.events
            .push(EventInstall::After(Box::new(move |ui, entity| {
                ui.after_commit(entity, move |cx, entity| {
                    cx.set_focus_return_region(entity.stable_id(), true)
                });
            })));
        self
    }

    /// Set the node's [`FocusPolicy`](crate::FocusPolicy) when built.
    pub fn focus_policy(mut self, policy: crate::FocusPolicy) -> Self {
        self.events
            .push(EventInstall::After(Box::new(move |ui, entity| {
                ui.after_commit(entity, move |cx, entity| {
                    cx.set_focus_policy(entity.stable_id(), Some(policy))
                });
            })));
        self
    }

    /// Declare this element a [`DirectionalFocusScope`](crate::DirectionalFocusScope)
    /// for keyboard 2D arrow navigation.
    pub fn directional_focus(mut self, scope: crate::DirectionalFocusScope) -> Self {
        self.events
            .push(EventInstall::After(Box::new(move |ui, entity| {
                ui.after_commit(entity, move |cx, entity| {
                    cx.set_directional_focus(entity.stable_id(), Some(scope))
                });
            })));
        self
    }

    fn focus_neighbor(
        mut self,
        direction: crate::FocusDirection,
        target: impl IntoProp<Option<StableNodeId>> + 'static,
    ) -> Self {
        let source = target.into_source();
        self.events
            .push(EventInstall::After(Box::new(move |ui, entity| {
                ui.after_commit(entity, move |cx, entity| {
                    cx.set_focus_neighbor(entity.stable_id(), direction, source.get())
                });
            })));
        self
    }

    /// Set the explicit upward focus neighbor (`ArrowUp` / D-pad Up).
    pub fn neighbor_up(self, target: impl IntoProp<Option<StableNodeId>> + 'static) -> Self {
        self.focus_neighbor(crate::FocusDirection::Up, target)
    }

    /// Set the explicit downward focus neighbor (`ArrowDown` / D-pad Down).
    pub fn neighbor_down(self, target: impl IntoProp<Option<StableNodeId>> + 'static) -> Self {
        self.focus_neighbor(crate::FocusDirection::Down, target)
    }

    /// Set the explicit leftward focus neighbor (`ArrowLeft` / D-pad Left).
    pub fn neighbor_left(self, target: impl IntoProp<Option<StableNodeId>> + 'static) -> Self {
        self.focus_neighbor(crate::FocusDirection::Left, target)
    }

    /// Set the explicit rightward focus neighbor (`ArrowRight` / D-pad Right).
    pub fn neighbor_right(self, target: impl IntoProp<Option<StableNodeId>> + 'static) -> Self {
        self.focus_neighbor(crate::FocusDirection::Right, target)
    }

    /// Register this node as a drop target for the specified kinds/formats/effects.
    pub fn drop_target(mut self, accepts: nana_ui_core::DropAccepts) -> Self {
        self.events
            .push(EventInstall::After(Box::new(move |ui, entity| {
                ui.after_commit(entity, move |cx, entity| {
                    cx.set_drop_target(entity, accepts)
                });
            })));
        self
    }

    /// Register this node as an internal drag source (`DragSource`).
    pub fn drag_source(mut self, source: crate::DragSource) -> Self {
        self.events
            .push(EventInstall::After(Box::new(move |ui, entity| {
                ui.after_commit(entity, move |cx, entity| cx.set_drag_source(entity, source));
            })));
        self
    }

    /// Record the entity this element is built as in `entity_ref`, beside
    /// any [`Self::node_ref`] it also fills.
    pub fn entity_ref(self, entity_ref: EntityRef<C>) -> Self {
        self.node_ref(entity_ref.node)
    }

    /// Name this node for assistive technology by `label`'s text while it
    /// has no non-empty name of its own (`aria-labelledby`): a select, a
    /// slider or a bare switch beside the caption that says what it is for.
    /// `label` is a [`NodeRef`], a node id or a closure choosing one,
    /// declared before this element or after it; the name follows it and
    /// the caption's text. See `view/labelled.rs`.
    pub fn labelled_by(mut self, label: impl IntoProp<Option<StableNodeId>>) -> Self {
        self.labelled_by = Some(Box::new(label.into_source()));
        self
    }

    /// Make this node a locale scope (`locale="ar"` in a template): the
    /// localized text under it, its own included, resolves in `locale`,
    /// shapes in its language, and the subtree lays out in its direction;
    /// `None` leaves the subtree to the scope above. A constant, a
    /// [`Locale`](crate::Locale) or a language tag such as `"ar"`, is set in
    /// the commit that creates the node; a signal or a closure moves the
    /// scope with its value. Literal text is not touched, and `lang` stays
    /// the language that text shapes in. See `view/relations.rs`.
    pub fn locale(mut self, locale: impl IntoProp<Option<crate::Locale>>) -> Self {
        self.locale = Some(Box::new(locale.into_source()));
        self
    }

    /// Set or bind `aria-selected` on any node (custom list items, grid
    /// cards) for assistive technology and `:selected` stylesheet rules.
    pub fn aria_selected(mut self, selected: impl IntoProp<Option<bool>>) -> Self {
        self.aria_selected = Some(Box::new(selected.into_source()));
        self
    }

    /// Say why this control, or the controls in this container, cannot be
    /// used now. Where the pointer rests on nothing usable, a tooltip tells
    /// it; a press, a wheel and the hover still go to what is underneath.
    /// Assistive technology hears it with each disabled control. The nearest
    /// reason above a control counts, and empty text says nothing: bind it
    /// beside what disables the controls.
    pub fn disabled_reason(mut self, reason: impl IntoProp<Arc<str>>) -> Self {
        self.disabled_reason = Some(Box::new(reason.into_source()));
        self
    }

    /// Set or bind the semantic native window hit-test behavior on this element
    /// (`Auto`, `Client`, `PassThrough`, `Drag`, `Resize(edge)`).
    pub fn hit_test(mut self, behavior: impl IntoProp<nana_ui_core::HitTestBehavior>) -> Self {
        self.hit_test = Some(Box::new(behavior.into_source()));
        self
    }

    /// The children, added in a block of ordinary Rust:
    ///
    /// ```ignore
    /// column().gap(8).with(|c| {
    ///     c.add(text("标题"));
    ///     for tag in ["a", "b"] {
    ///         c.add(text(tag));
    ///     }
    /// })
    /// ```
    ///
    /// The block runs once, while the view is built: a `for` or `if` in it
    /// shapes the tree then and does not follow data. For structure that
    /// follows data, add an [`each`](super::each) or a
    /// [`when`](super::when).
    pub fn with(self, add: impl FnOnce(&mut Children)) -> El<C, Vec<AnyView>> {
        let mut children = Children(Vec::new());
        add(&mut children);
        self.children(children.0)
    }

    /// Replace the children.
    pub fn children<K2: IntoView>(self, children: K2) -> El<C, K2> {
        El {
            component: self.component,
            key: self.key,
            node_refs: self.node_refs,
            labelled_by: self.labelled_by,
            locale: self.locale,
            aria_selected: self.aria_selected,
            disabled_reason: self.disabled_reason,
            hit_test: self.hit_test,
            bindings: self.bindings,
            events: self.events,
            implicit: self.implicit,
            moves: self.moves,
            shared_element: self.shared_element,
            slots: self.slots,
            classes: self.classes,
            sheets: self.sheets,
            inline_styles: self.inline_styles,
            children: Box::new(children),
            site: self.site,
            source: self.source,
        }
    }

    /// Hand `view` to the component by the id of its one root, for a slot
    /// the component places itself (a shell region): `view` is built
    /// first, `write` gives the component its id, and the component's
    /// `slot_assembler` places it once the tree commits. See
    /// [`Self::child_slot`] for a slot that is a child of this node.
    pub fn slot<V: IntoView>(
        mut self,
        view: V,
        write: impl FnOnce(C, StableNodeId) -> C + 'static,
    ) -> Self {
        self.slots.push(Slot {
            view: view.into_any(),
            write: Box::new(write),
            child: false,
        });
        self
    }

    /// Like [`Self::slot`], for a slot that is this node's own child (a
    /// section's header, a list item's leading icon): its root is inserted
    /// here, in slot order, before [`Self::children`].
    pub fn child_slot<V: IntoView>(
        mut self,
        view: V,
        write: impl FnOnce(C, StableNodeId) -> C + 'static,
    ) -> Self {
        self.slots.push(Slot {
            view: view.into_any(),
            write: Box::new(write),
            child: true,
        });
        self
    }

    /// When a binding changes one of these properties, play from the value
    /// shown to the new one instead of jumping (CSS `transition`). Runs on
    /// the compositor track; the logical style takes the new value at once.
    pub fn animate(mut self, implicit: impl IntoIterator<Item = super::Implicit>) -> Self {
        self.implicit.extend(implicit);
        self
    }

    /// When layout moves this node within its parent (a sibling before it
    /// grows, appears, goes or changes place), slide it over `duration`
    /// from where it was shown instead of jumping (FLIP, on the compositor,
    /// with the theme's standard easing). A move that interrupts a slide
    /// starts from where the node is shown. The node lands without a slide
    /// when it first appears, when it is taken out of the flow or put back
    /// (absolute or fixed positioning), when it changes parent, while it has
    /// no size, and under reduced motion. Its parent moving with it is not
    /// a move: only the place within the parent counts.
    pub fn moves(mut self, duration: std::time::Duration) -> Self {
        self.moves = Some(duration);
        self
    }

    fn shared_element_mut(&mut self) -> &mut SharedElementBinding {
        self.shared_element.get_or_insert_with(|| {
            Box::new(SharedElementBinding {
                key: None,
                transition: None,
                on_complete: None,
            })
        })
    }

    /// Participate in cross-node shared-element hero transitions under `key`.
    pub fn shared_element(mut self, key: impl Into<nana_ui_core::SharedElementKey>) -> Self {
        self.shared_element_mut().key = Some(key.into());
        self
    }

    /// Participate in cross-node shared-element hero transitions with an
    /// explicit [`SharedElementTransition`](nana_ui_core::SharedElementTransition).
    pub fn shared_element_with(
        mut self,
        key: impl Into<nana_ui_core::SharedElementKey>,
        transition: nana_ui_core::SharedElementTransition,
    ) -> Self {
        let entry = self.shared_element_mut();
        entry.key = Some(key.into());
        entry.transition = Some(transition);
        self
    }

    /// Invoked when this element's incoming shared-element hero transition
    /// finishes on its `#87` completion deadline or is cancelled.
    pub fn on_shared_element_complete(
        mut self,
        callback: impl FnOnce(StableNodeId, crate::AnimationEventKind) + Send + 'static,
    ) -> Self {
        self.shared_element_mut().on_complete = Some(Box::new(callback));
        self
    }
}

impl<C: ComponentView, K> El<C, K> {
    /// The element without its children, and the children: the head builds
    /// through code that is generic over the component type alone.
    fn split(self) -> (El<C>, Box<K>) {
        let El {
            component,
            key,
            node_refs,
            labelled_by,
            locale,
            aria_selected,
            disabled_reason,
            hit_test,
            bindings,
            events,
            implicit,
            moves,
            shared_element,
            slots,
            classes,
            sheets,
            inline_styles,
            children,
            site,
            source,
        } = self;
        let head = El {
            component,
            key,
            node_refs,
            labelled_by,
            locale,
            aria_selected,
            disabled_reason,
            hit_test,
            bindings,
            events,
            implicit,
            moves,
            shared_element,
            slots,
            classes,
            sheets,
            inline_styles,
            children: Box::new(()),
            site,
            source,
        };
        (head, children)
    }
}

/// The slot roots an element adopts as its children, with the keys they
/// were declared with.
type Adopted = Vec<(StableNodeId, Option<Cow<'static, str>>)>;

impl<C: ComponentView> El<C> {
    /// Build this element's own node: its slots, classes, bindings and
    /// events. Returns the entity and the slot roots to adopt as its
    /// children; `None` when the build failed.
    fn place_node(self, vb: &mut ViewBuilder<'_, '_, '_>) -> Option<(Entity<C>, Adopted)> {
        let El {
            mut component,
            key,
            node_refs,
            labelled_by,
            locale,
            aria_selected,
            disabled_reason,
            hit_test,
            mut bindings,
            events,
            mut implicit,
            moves,
            shared_element,
            slots,
            classes,
            sheets,
            inline_styles,
            children: _,
            site,
            source,
        } = self;
        let styled = classes.iter().flat_map(|classes| classes.sheets());
        for sheet in sheets.into_iter().chain(styled) {
            if sheet.has_font_faces()
                && !vb
                    .st
                    .parts
                    .font_face_sheets
                    .iter()
                    .any(|existing| std::ptr::eq(*existing, sheet))
            {
                vb.st.parts.font_face_sheets.push(sheet);
            }
        }
        if let Some(classes) = classes {
            let media_env = vb.ui.media_env();
            implicit.extend_from_slice(classes.apply(
                &mut component,
                &mut bindings,
                inline_styles.map(|inline| inline.layer),
                media_env,
                &mut vb.st.parts.media_signals,
            ));
        } else if let Some(inline) = inline_styles {
            inline.apply_direct(&mut component, &mut bindings, site);
        }
        let mut adopt = Vec::new();
        for slot in slots {
            match &mut vb.build_slot(slot.view)[..] {
                [(root, key)] => {
                    component = (slot.write)(component, *root);
                    if slot.child {
                        adopt.push((*root, key.take()));
                    } else if let Some(key) = key.take() {
                        // the composite places it; its path still names it
                        vb.ui
                            .key_slot(*root, crate::framework::AssemblyKey::from(key));
                    }
                }
                // A failed build already recorded its error.
                [] if vb.ui.failed() => {}
                _ => {
                    vb.ui.fail::<C>(FrameworkError::InvalidInput);
                }
            }
        }
        // The first run is the initial value: evaluate under the node's own
        // effect so what it reads becomes its dependencies.
        let effect = (!bindings.is_empty()).then(|| {
            let effect =
                reactive::create_effect(vb.st.tag, EffectTarget::Node(UNBUILT), None, site);
            reactive::run_tracked(effect, || bindings.apply(&mut component));
            effect
        });
        if bindings.interactive.as_ref().is_some_and(|interactive| {
            interactive.used_pseudos & (super::PSEUDO_HOVER | super::PSEUDO_ACTIVE) != 0
        }) {
            component.enable_interactive_pointer();
        }
        let entity = vb.place(key, component);
        let id = entity.stable_id();
        if id == UNBUILT {
            if let Some(effect) = effect {
                reactive::dispose_effect(effect);
            }
            return None;
        }
        for node_ref in node_refs {
            node_ref.set(Some(id));
        }
        // The rule its classes give it, in the commit that creates it: the
        // node lays out in its bucket from its first frame.
        if let Some(rule) = bindings
            .responsive
            .as_mut()
            .and_then(super::style::ResponsiveBinding::initial)
        {
            vb.ui.mutations().set_responsive(id, rule);
        }
        if labelled_by.is_some()
            || locale.is_some()
            || aria_selected.is_some()
            || disabled_reason.is_some()
            || hit_test.is_some()
        {
            super::relations::bind(
                vb,
                id,
                labelled_by.map(|label| *label),
                locale.map(|locale| *locale),
                aria_selected.map(|selected| *selected),
                disabled_reason.map(|reason| *reason),
                hit_test.map(|behavior| *behavior),
                site,
            );
        }
        let interactive = bindings.interactive.take();
        let motion = bindings.motion.take();
        if let Some(effect) = effect {
            reactive::set_effect_target(effect, EffectTarget::Node(id));
            vb.st
                .parts
                .nodes
                .push((id, effect, Box::new(bindings), source));
        }
        if let Some(interactive) = interactive {
            vb.st.parts.interactive.push((id, interactive));
        }
        if let Some(motion) = motion {
            vb.st.parts.motion.push((id, motion));
        }
        if !implicit.is_empty() {
            vb.st.parts.implicit.push((id, implicit.into_boxed_slice()));
        }
        if let Some(duration) = moves {
            vb.st.parts.moves.push((id, duration));
        }
        if let Some(shared) = shared_element
            && let Some(key) = shared.key
        {
            vb.st.parts.shared_elements.push(SharedElementDecl {
                id,
                key,
                transition: shared.transition,
                on_complete: shared.on_complete,
            });
        }
        for install in events {
            match install {
                EventInstall::On(on) => vb.ui.on_erased(id, on),
                EventInstall::After(install) => install(vb.ui, entity),
            }
        }
        Some((entity, adopt))
    }
    /// Build this element as the container of a structural view, which
    /// builds the children under it itself: the node with its classes,
    /// bindings and events, and no slots. `None` when the build failed.
    #[doc(hidden)]
    pub fn place(self, vb: &mut ViewBuilder<'_, '_, '_>) -> Option<Entity<C>> {
        debug_assert!(
            self.slots.is_empty()
                && C::BEHAVIOR.slot_assembler.is_none()
                && C::BEHAVIOR.assembler.is_none(),
            "a structural container takes no slots and assembles nothing"
        );
        self.place_node(vb).map(|(entity, _)| entity)
    }
}

impl<C: ComponentView, K: IntoView> IntoView for El<C, K> {
    fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
        let (head, children) = self.split();
        if vb.should_defer() {
            build_el_deferred(head, vb, children.into_any());
            return;
        }
        let mut children = Some(children);
        build_el(head, vb, &mut |vb| {
            if let Some(children) = children.take() {
                children.build(vb);
            }
        });
    }
}

/// Build `head`'s node and push its `children` and cleanup scope onto `vb`'s
/// heap task stack so arbitrary tree depths use O(1) call stack.
#[inline(never)]
fn build_el_deferred<C: ComponentView>(
    head: El<C>,
    vb: &mut ViewBuilder<'_, '_, '_>,
    children: AnyView,
) {
    let Some((entity, adopt)) = head.place_node(vb) else {
        return;
    };
    let id = entity.stable_id();
    let pending = vb.st.pending_key.take();
    let mut child_level = Level {
        host: Some(id),
        ..Level::default()
    };
    let nested_ui = vb.ui.enter_nest(id);
    for (root, key) in adopt {
        vb.ui.adopt_as(root, key);
        child_level.slots.push(SlotItem::Node(root));
    }
    vb.st.levels.push(child_level);
    let assemble = C::BEHAVIOR.slot_assembler.is_some() || C::BEHAVIOR.assembler.is_some();
    vb.st.tasks.push(ViewTask::LeaveEl {
        id,
        type_id: TypeId::of::<C>(),
        assemble,
        pending,
        nested_ui,
    });
    vb.push_build_any(children);
}

/// Build `head`'s node and, under it, its adopted slot roots and then
/// `children`. Generic over the component type alone: the children arrive
/// as one dynamic call, so a container literal does not copy this body.
#[inline(never)]
fn build_el<C: ComponentView>(
    head: El<C>,
    vb: &mut ViewBuilder<'_, '_, '_>,
    children: &mut dyn FnMut(&mut ViewBuilder<'_, '_, '_>),
) {
    let Some((entity, mut adopt)) = head.place_node(vb) else {
        return;
    };
    let id = entity.stable_id();
    vb.nest_dyn(id, &mut |vb| {
        for (root, key) in std::mem::take(&mut adopt) {
            vb.ui.adopt_as(root, key);
            vb.level().slots.push(SlotItem::Node(root));
        }
        children(vb);
    });
    // After its children, whose entries went in above, and after its
    // slots, built before it: a composite assembles once everything it
    // takes is assembled, so its own patches to that content stand.
    if C::BEHAVIOR.slot_assembler.is_some() || C::BEHAVIOR.assembler.is_some() {
        vb.st.parts.assemble.push((id, TypeId::of::<C>()));
    }
}
