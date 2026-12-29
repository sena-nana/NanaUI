//! Structured diff review. The application owns the buffer and feeds hunks.

use std::sync::Arc;

use nana_ui_core::{
    AlignSpec, ButtonKind, ControlSize, FlexDirection, LengthSpec, OverflowSpec, PositionSpec,
    SemanticColorRole, SpacingStep,
};

use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentView, Entity, FocusWithinChanged,
    FrameworkError, InteractionState, MutationQueue, NodeKind, NodeStyle, PointerHoverChanged,
    RowToolsPresence, ScrollAxes, ScrollView, StableNodeId, UiWorld,
};
use nana_ui_runtime::{Activate, Button, Stack, Text};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiffLineKind {
    #[default]
    Context,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub old_number: Option<u32>,
    pub new_number: Option<u32>,
    pub kind: DiffLineKind,
    pub text: Arc<str>,
}

impl DiffLine {
    pub fn context(old_number: u32, new_number: u32, text: impl Into<Arc<str>>) -> Self {
        Self {
            old_number: Some(old_number),
            new_number: Some(new_number),
            kind: DiffLineKind::Context,
            text: text.into(),
        }
    }

    pub fn added(new_number: u32, text: impl Into<Arc<str>>) -> Self {
        Self {
            old_number: None,
            new_number: Some(new_number),
            kind: DiffLineKind::Added,
            text: text.into(),
        }
    }

    pub fn removed(old_number: u32, text: impl Into<Arc<str>>) -> Self {
        Self {
            old_number: Some(old_number),
            new_number: None,
            kind: DiffLineKind::Removed,
            text: text.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffHunk {
    pub header: Arc<str>,
    pub lines: Arc<[DiffLine]>,
}

impl DiffHunk {
    pub fn new(header: impl Into<Arc<str>>, lines: impl Into<Arc<[DiffLine]>>) -> Self {
        Self {
            header: header.into(),
            lines: lines.into(),
        }
    }

    /// Parses a single unified hunk body using start line numbers from
    /// `header` (`@@ -a,b +c,d @@`).
    pub fn from_unified<'a>(
        header: impl Into<Arc<str>>,
        lines: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        let header: Arc<str> = header.into();
        let (mut old_line, mut new_line) = parse_unified_hunk_starts(&header).unwrap_or((1, 1));
        let mut parsed = Vec::new();
        for raw_line in lines {
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            if line.starts_with('\\') {
                continue;
            }
            if let Some(added) = line.strip_prefix('+') {
                parsed.push(DiffLine::added(new_line, added));
                new_line = new_line.saturating_add(1);
            } else if let Some(removed) = line.strip_prefix('-') {
                parsed.push(DiffLine::removed(old_line, removed));
                old_line = old_line.saturating_add(1);
            } else {
                let context = line.strip_prefix(' ').unwrap_or(line);
                parsed.push(DiffLine::context(old_line, new_line, context));
                old_line = old_line.saturating_add(1);
                new_line = new_line.saturating_add(1);
            }
        }
        Self::new(header, parsed)
    }

    /// Parses a unified diff patch string into [`DiffHunk`] values.
    pub fn parse_unified(raw: &str) -> Vec<Self> {
        let mut hunks = Vec::new();
        let mut current_header: Option<String> = None;
        let mut current_lines: Vec<&str> = Vec::new();
        let mut in_hunk = false;
        let mut saw_diff_marker = false;
        // Lines the current hunk header still promises, old and new side. Until
        // both run out, a body line is never a file header: removing `-- note`
        // reads `--- note`.
        let mut expected = (0u32, 0u32);

        let flush = |hunks: &mut Vec<Self>, header: &mut Option<String>, lines: &mut Vec<&str>| {
            if !lines.is_empty() {
                let h = header.take().unwrap_or_default();
                hunks.push(Self::from_unified(h, lines.drain(..)));
            } else {
                *header = None;
            }
        };

        for raw_line in raw.lines() {
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            if expected != (0, 0) {
                let (old, new) = match line.as_bytes().first() {
                    Some(b'-') => (1, 0),
                    Some(b'+') => (0, 1),
                    Some(b' ') | None => (1, 1),
                    Some(_) => (0, 0),
                };
                if (old, new) != (0, 0) {
                    expected.0 = expected.0.saturating_sub(old);
                    expected.1 = expected.1.saturating_sub(new);
                    current_lines.push(line);
                    continue;
                }
            }
            if let Some(rest) = line.strip_prefix("@@")
                && (rest.is_empty() || rest.starts_with(' ') || rest.starts_with('-'))
            {
                flush(&mut hunks, &mut current_header, &mut current_lines);
                saw_diff_marker = true;
                in_hunk = true;
                expected = parse_unified_hunk_lengths(line).unwrap_or_default();
                current_header = Some(line.to_owned());
                continue;
            }
            if line.starts_with("diff --git ")
                || line.starts_with("index ")
                || line.starts_with("new file mode ")
                || line.starts_with("deleted file mode ")
                || line.starts_with("--- ")
                || line.starts_with("+++ ")
            {
                if in_hunk {
                    flush(&mut hunks, &mut current_header, &mut current_lines);
                    in_hunk = false;
                }
                if line.starts_with("diff --git ")
                    || line.starts_with("--- ")
                    || line.starts_with("+++ ")
                {
                    saw_diff_marker = true;
                }
                if let Some(path) = line
                    .strip_prefix("+++ ")
                    .or_else(|| line.strip_prefix("--- "))
                {
                    let cleaned = path
                        .trim_start_matches("b/")
                        .trim_start_matches("a/")
                        .trim();
                    if !cleaned.is_empty() && cleaned != "/dev/null" {
                        current_header = Some(cleaned.to_owned());
                    }
                }
                continue;
            }
            if !saw_diff_marker {
                continue;
            }
            if in_hunk || line.starts_with('+') || line.starts_with('-') {
                in_hunk = true;
                current_lines.push(line);
            }
        }

        flush(&mut hunks, &mut current_header, &mut current_lines);
        if saw_diff_marker { hunks } else { Vec::new() }
    }
}

/// How many old and new lines `@@ -a,b +c,d @@` covers. An omitted count is one.
fn parse_unified_hunk_lengths(header: &str) -> Option<(u32, u32)> {
    let mut ranges = header.strip_prefix("@@ -")?.split_whitespace();
    let length = |range: &str| {
        range
            .split_once(',')
            .map_or(Some(1), |(_, count)| count.parse().ok())
    };
    Some((
        length(ranges.next()?)?,
        length(ranges.next()?.strip_prefix('+')?)?,
    ))
}

fn parse_unified_hunk_starts(header: &str) -> Option<(u32, u32)> {
    let rest = header.strip_prefix("@@")?;
    let (old_part, new_part) = rest.split_once('+')?;
    let old_start = old_part
        .trim()
        .trim_start_matches('-')
        .split(',')
        .next()?
        .parse::<u32>()
        .ok()?;
    let new_start = new_part
        .trim()
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse::<u32>()
        .ok()?;
    Some((old_start, new_start))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiffLayout {
    #[default]
    Unified,
    Split,
}

/// Controls which review actions (hunk-level and/or line-level) [`DiffView`] mounts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiffReviewActions {
    /// Read-only review: omit all hunk and line accept/reject actions.
    None,
    /// Show accept/reject actions only on each hunk header row.
    HunkOnly,
    /// Show accept/reject actions only on changed lines.
    LineOnly,
    /// Show accept/reject actions on both hunk header rows and changed lines.
    #[default]
    HunkAndLine,
}

impl DiffReviewActions {
    pub const fn shows_hunk(self) -> bool {
        matches!(self, Self::HunkOnly | Self::HunkAndLine)
    }

    pub const fn shows_line(self) -> bool {
        matches!(self, Self::LineOnly | Self::HunkAndLine)
    }
}

impl From<bool> for DiffReviewActions {
    fn from(enabled: bool) -> Self {
        if enabled {
            Self::HunkAndLine
        } else {
            Self::None
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffEvent {
    HunkAccepted { hunk: usize },
    HunkRejected { hunk: usize },
    LineAccepted { hunk: usize, line: usize },
    LineRejected { hunk: usize, line: usize },
    LayoutChanged { layout: DiffLayout },
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiffView {
    pub hunks: Arc<[DiffHunk]>,
    pub layout: DiffLayout,
    pub disabled: bool,
    /// Whether hunks and lines carry accept / reject actions. A read-only
    /// review (a commit, the working tree) uses [`DiffReviewActions::None`].
    pub review_actions: DiffReviewActions,
    /// Optional custom label for accept actions (defaults to framework strings).
    pub accept_label: Option<Arc<str>>,
    /// Optional custom label for reject actions (defaults to framework strings).
    pub reject_label: Option<Arc<str>>,
    /// Whether accept buttons are shown when [`Self::review_actions`] enables actions.
    pub allow_accept: bool,
    /// Whether reject buttons are shown when [`Self::review_actions`] enables actions.
    pub allow_reject: bool,
    /// Whether a line's actions show only while the pointer is over that line
    /// or focus is on one of them. See [`Self::line_actions_on_hover`].
    pub line_actions_on_hover: bool,
    /// Whether the unified / split buttons show above the hunks. See
    /// [`Self::layout_toolbar`].
    pub layout_toolbar: bool,
    pub style: NodeStyle,
    wired: Vec<StableNodeId>,
}

impl DiffView {
    pub fn new(hunks: impl Into<Arc<[DiffHunk]>>) -> Self {
        let mut style = NodeStyle::default().surface(SemanticColorRole::Surface);
        let layout = Arc::make_mut(&mut style.layout);
        layout.position = PositionSpec::Relative;
        layout.direction = Some(FlexDirection::Column);
        layout.gap = Some(LengthSpec::Px(8.0));
        layout.width = Some(LengthSpec::Fill);
        layout.height = Some(LengthSpec::Fill);
        layout.min_width = Some(LengthSpec::Px(0.0));
        layout.min_height = Some(LengthSpec::Px(0.0));
        layout.overflow_x = OverflowSpec::Hidden;
        layout.overflow_y = OverflowSpec::Hidden;
        layout.text_ext.font_family = Some("Cascadia Mono".to_owned());
        nana_ui_runtime::__framework::theme_intent::font(layout, nana_ui_core::TypeRole::Meta);
        Self {
            hunks: hunks.into(),
            layout: DiffLayout::Unified,
            disabled: false,
            review_actions: DiffReviewActions::HunkAndLine,
            accept_label: None,
            reject_label: None,
            allow_accept: true,
            allow_reject: true,
            line_actions_on_hover: false,
            layout_toolbar: true,
            style,
            wired: Vec::new(),
        }
    }

    pub fn layout(mut self, layout: DiffLayout) -> Self {
        self.layout = layout;
        self
    }

    /// Configure whether hunk and/or line accept / reject actions are shown.
    /// Accepts [`DiffReviewActions`] or a `bool` (`true` = `HunkAndLine`, `false` = `None`).
    pub fn review_actions(mut self, review_actions: impl Into<DiffReviewActions>) -> Self {
        self.review_actions = review_actions.into();
        self
    }

    /// Override the label used for accept action buttons.
    pub fn accept_label(mut self, label: impl Into<Arc<str>>) -> Self {
        self.accept_label = Some(label.into());
        self
    }

    /// Override the label used for reject action buttons.
    pub fn reject_label(mut self, label: impl Into<Arc<str>>) -> Self {
        self.reject_label = Some(label.into());
        self
    }

    /// Enable or omit accept buttons when [`Self::review_actions`] is active.
    pub fn allow_accept(mut self, allow: bool) -> Self {
        self.allow_accept = allow;
        self
    }

    /// Enable or omit reject buttons when [`Self::review_actions`] is active.
    pub fn allow_reject(mut self, allow: bool) -> Self {
        self.allow_reject = allow;
        self
    }

    /// Show a line's accept / reject actions only while the pointer is over
    /// that line or focus is on one of them (default `false`: always shown).
    /// Put-away actions keep their place, their Tab stop and their
    /// accessibility node, so revealing them moves nothing. Hunk actions are
    /// not affected.
    pub fn line_actions_on_hover(mut self, on_hover: bool) -> Self {
        self.line_actions_on_hover = on_hover;
        self
    }

    /// Show the unified / split buttons above the hunks (default `true`).
    /// Without them the application sets [`Self::layout`] itself, for example
    /// once for a page that stacks several diffs.
    pub fn layout_toolbar(mut self, shown: bool) -> Self {
        self.layout_toolbar = shown;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }
}

impl ComponentView for DiffView {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::DIFF.type_id);

    const BEHAVIOR: nana_ui_runtime::scene_contract::TypeBehavior<Self> =
        nana_ui_runtime::scene_contract::TypeBehavior {
            assembler: Some(Self::assemble),
            ..nana_ui_runtime::scene_contract::TypeBehavior::NONE
        };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element { tag: "diff".into() }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &self.style,
            InteractionState {
                pointer_events: !self.disabled,
                focusable: false,
            },
            AccessibilityState {
                role: AccessibilityRole::Generic,
                label: Some(Arc::clone(&world.framework_strings().diff_title)),
                disabled: self.disabled,
                ..Default::default()
            },
        );
    }
}

#[derive(Clone, Copy)]
enum DiffActionTarget {
    Unified,
    Split,
    HunkAccept(usize),
    HunkReject(usize),
    LineAccept(usize, usize),
    LineReject(usize, usize),
}

struct DiffActionConfig<'a> {
    mode: DiffReviewActions,
    accept_label: Option<&'a str>,
    reject_label: Option<&'a str>,
    allow_accept: bool,
    allow_reject: bool,
    line_actions_on_hover: bool,
}

/// The controls one assembly mounted, to be wired once the tree is in place.
#[derive(Default)]
struct DiffTargets {
    actions: Vec<(Entity<Button>, DiffActionTarget)>,
    /// Line rows and the actions their hover and focus reveal.
    reveals: Vec<(Entity<Stack>, Entity<DiffLineActions>)>,
}

/// A line's actions while [`DiffView::line_actions_on_hover`] is on: laid out
/// at all times, drawn only while the line is hovered or focus is inside it.
#[derive(Clone, PartialEq)]
struct DiffLineActions {
    presence: RowToolsPresence,
    /// Whether its line already reports hover and focus to it.
    wired: bool,
    style: NodeStyle,
}

impl DiffLineActions {
    fn new() -> Self {
        Self {
            presence: RowToolsPresence::default(),
            wired: false,
            style: Stack::row(LINE_GAP)
                .align(AlignSpec::Center)
                .shrink(0.0)
                .node_style(),
        }
    }
}

impl ComponentView for DiffLineActions {
    /// Where the pointer and the focus are is the user's, not a prop: new
    /// hunks under a resting pointer keep the actions it revealed.
    fn reconcile(&mut self, next: Self) {
        self.style = next.style;
    }

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "diff-line-actions".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let mut style = self.style.clone();
        if !self.presence.revealed() {
            Arc::make_mut(&mut style.layout).opacity = Some(0.0);
        }
        project_common(
            id,
            world,
            mutations,
            &style,
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            AccessibilityState::default(),
        );
    }
}

impl DiffActionConfig<'_> {
    fn shows_hunk(&self) -> bool {
        self.mode.shows_hunk() && (self.allow_accept || self.allow_reject)
    }

    fn shows_line(&self) -> bool {
        self.mode.shows_line() && (self.allow_accept || self.allow_reject)
    }
}

impl DiffView {
    pub fn assemble(cx: &mut AppContext, diff: Entity<DiffView>) -> Result<bool, FrameworkError> {
        let snapshot = cx.read(diff, Clone::clone)?;
        let strings = nana_ui_runtime::__framework::world_framework_strings(cx.world()).clone();
        let mut targets = DiffTargets::default();
        let cfg = DiffActionConfig {
            mode: snapshot.review_actions,
            accept_label: snapshot.accept_label.as_deref(),
            reject_label: snapshot.reject_label.as_deref(),
            allow_accept: snapshot.allow_accept,
            allow_reject: snapshot.allow_reject,
            line_actions_on_hover: snapshot.line_actions_on_hover,
        };
        cx.mount(diff, |ui| {
            if snapshot.layout_toolbar {
                let unified = snapshot.layout == DiffLayout::Unified;
                let mut toolbar = NodeStyle::default();
                {
                    let layout = Arc::make_mut(&mut toolbar.layout);
                    layout.direction = Some(FlexDirection::Row);
                    layout.align_items = AlignSpec::Center;
                    layout.gap = Some(LengthSpec::Px(8.0));
                }
                ui.with_child(
                    "toolbar",
                    Stack::from_layout(toolbar.layout.as_ref().clone()),
                    |ui| {
                        let unified_btn = ui.child(
                            "layout-unified",
                            Button::new(strings.diff_unified.as_ref())
                                .kind(if unified {
                                    ButtonKind::Selected
                                } else {
                                    ButtonKind::Subtle
                                })
                                .size(ControlSize::Small)
                                .disabled(snapshot.disabled),
                        )?;
                        targets
                            .actions
                            .push((unified_btn, DiffActionTarget::Unified));
                        let split_btn = ui.child(
                            "layout-split",
                            Button::new(strings.diff_split.as_ref())
                                .kind(if unified {
                                    ButtonKind::Subtle
                                } else {
                                    ButtonKind::Selected
                                })
                                .size(ControlSize::Small)
                                .disabled(snapshot.disabled),
                        )?;
                        targets.actions.push((split_btn, DiffActionTarget::Split));
                        Ok(())
                    },
                )?;
            }

            let mut scroll_style = NodeStyle::default();
            {
                let layout = Arc::make_mut(&mut scroll_style.layout);
                layout.flex_grow = Some(1.0);
                layout.flex_shrink = Some(1.0);
                layout.min_width = Some(LengthSpec::Px(0.0));
                layout.min_height = Some(LengthSpec::Px(0.0));
                layout.allow_shrink = true;
                layout.width = Some(LengthSpec::Fill);
            }
            ui.with_child(
                "body",
                ScrollView::new(ScrollAxes::Vertical).style(scroll_style),
                |ui| {
                    for (hunk_index, hunk) in snapshot.hunks.iter().enumerate() {
                        mount_hunk(
                            ui,
                            &strings,
                            hunk_index,
                            hunk,
                            snapshot.layout,
                            snapshot.disabled,
                            &cfg,
                            &mut targets,
                        )?;
                    }
                    Ok(())
                },
            )?;
            Ok(())
        })?;
        Self::wire_line_reveals(cx, &targets.reveals)?;
        Self::wire_actions(cx, diff, &targets.actions)
    }

    /// Each line tells its own actions about the pointer and the focus, so a
    /// pointer crossing the diff writes only the lines it leaves and enters.
    fn wire_line_reveals(
        cx: &mut AppContext,
        reveals: &[(Entity<Stack>, Entity<DiffLineActions>)],
    ) -> Result<(), FrameworkError> {
        for &(line, actions) in reveals {
            if cx.read(actions, |actions| actions.wired)? {
                continue;
            }
            cx.observe(line, actions, |actions, event: &PointerHoverChanged, _| {
                actions.presence.hovered = event.hovered;
            })?;
            cx.observe(line, actions, |actions, event: &FocusWithinChanged, _| {
                actions.presence.focus_within = event.focused;
            })?;
            cx.update_component(actions, |actions, _| actions.wired = true)?;
        }
        Ok(())
    }

    fn wire_actions(
        cx: &mut AppContext,
        diff: Entity<DiffView>,
        action_targets: &[(Entity<Button>, DiffActionTarget)],
    ) -> Result<bool, FrameworkError> {
        for &(button, target) in action_targets {
            let source = button.stable_id();
            match target {
                DiffActionTarget::Unified => {
                    Self::observe_once(cx, source, diff, |view, _: &Activate, vcx| {
                        if view.disabled || view.layout == DiffLayout::Unified {
                            return;
                        }
                        view.layout = DiffLayout::Unified;
                        vcx.emit(DiffEvent::LayoutChanged {
                            layout: DiffLayout::Unified,
                        });
                    })?;
                }
                DiffActionTarget::Split => {
                    Self::observe_once(cx, source, diff, |view, _: &Activate, vcx| {
                        if view.disabled || view.layout == DiffLayout::Split {
                            return;
                        }
                        view.layout = DiffLayout::Split;
                        vcx.emit(DiffEvent::LayoutChanged {
                            layout: DiffLayout::Split,
                        });
                    })?;
                }
                DiffActionTarget::HunkAccept(hunk) => {
                    Self::observe_once(cx, source, diff, move |view, _: &Activate, vcx| {
                        if !view.disabled {
                            vcx.emit(DiffEvent::HunkAccepted { hunk });
                        }
                    })?;
                }
                DiffActionTarget::HunkReject(hunk) => {
                    Self::observe_once(cx, source, diff, move |view, _: &Activate, vcx| {
                        if !view.disabled {
                            vcx.emit(DiffEvent::HunkRejected { hunk });
                        }
                    })?;
                }
                DiffActionTarget::LineAccept(hunk, line) => {
                    Self::observe_once(cx, source, diff, move |view, _: &Activate, vcx| {
                        if !view.disabled {
                            vcx.emit(DiffEvent::LineAccepted { hunk, line });
                        }
                    })?;
                }
                DiffActionTarget::LineReject(hunk, line) => {
                    Self::observe_once(cx, source, diff, move |view, _: &Activate, vcx| {
                        if !view.disabled {
                            vcx.emit(DiffEvent::LineRejected { hunk, line });
                        }
                    })?;
                }
            }
        }
        Ok(true)
    }

    fn observe_once(
        cx: &mut AppContext,
        source: StableNodeId,
        diff: Entity<DiffView>,
        handler: impl FnMut(&mut DiffView, &Activate, &mut nana_ui_runtime::ViewContext<'_, DiffView>)
        + Send
        + 'static,
    ) -> Result<(), FrameworkError> {
        let already = cx.read(diff, |view| view.wired.contains(&source))?;
        if already {
            return Ok(());
        }
        cx.observe(Entity::<Button>::from_stable_id(source), diff, handler)?;
        cx.update_component(diff, |view, _| {
            view.wired.push(source);
        })?;
        Ok(())
    }
}

#[cfg(test)]
fn find_labeled_button(
    context: &AppContext,
    root: StableNodeId,
    label: &str,
) -> Option<StableNodeId> {
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        let Some(node) = context.world().node(id) else {
            continue;
        };
        stack.extend(node.children.iter().rev().copied());
        if context.world().text(id) == Some(label)
            || context
                .world()
                .accessibility(id)
                .is_some_and(|state| state.label.as_deref() == Some(label))
        {
            return Some(id);
        }
    }
    None
}

/// A hunk action's label, from its framework template.
fn hunk_label(template: &str, hunk: usize) -> String {
    nana_ui_core::framework_strings::fill(template, &[("hunk", &hunk)])
}

/// A line action's label, from its framework template.
fn line_label(template: &str, hunk: usize, line: usize) -> String {
    nana_ui_core::framework_strings::fill(template, &[("hunk", &hunk), ("line", &line)])
}

#[allow(clippy::too_many_arguments)]
fn mount_hunk(
    ui: &mut nana_ui_runtime::AssemblyScope<'_>,
    strings: &nana_ui_core::FrameworkStrings,
    hunk_index: usize,
    hunk: &DiffHunk,
    layout: DiffLayout,
    disabled: bool,
    cfg: &DiffActionConfig<'_>,
    targets: &mut DiffTargets,
) -> Result<(), FrameworkError> {
    let hunk_stack = Stack::column(0.0)
        .width(LengthSpec::Fill)
        .min_width(LengthSpec::Px(0.0))
        .gap_step(SpacingStep::Xxs)
        .padding_step(SpacingStep::Md, SpacingStep::Md)
        .radius(nana_ui_core::RadiusTier::Sm)
        .surface(SemanticColorRole::Subtle)
        .with_layout(|style| {
            style.allow_shrink = true;
            style.overflow_x = OverflowSpec::Hidden;
        });
    ui.with_child(format!("hunk-{hunk_index}"), hunk_stack, |ui| {
        // Nothing to say and nothing to press: no empty row.
        if !hunk.header.is_empty() || cfg.shows_hunk() {
            let header_row = Stack::bar(0.0)
                .gap_step(SpacingStep::Sm)
                .align(AlignSpec::Center)
                .min_width(LengthSpec::Px(0.0))
                .with_layout(|style| {
                    style.allow_shrink = true;
                    style.overflow_x = OverflowSpec::Hidden;
                });
            ui.with_child("header-row", header_row, |ui| {
                let mut header_style = muted_text();
                {
                    let layout = Arc::make_mut(&mut header_style.layout);
                    layout.flex_grow = Some(1.0);
                    layout.flex_shrink = Some(1.0);
                    layout.min_width = Some(LengthSpec::Px(0.0));
                    layout.allow_shrink = true;
                    layout.overflow_x = OverflowSpec::Hidden;
                }
                ui.child(
                    "header",
                    Text::new(hunk.header.as_ref())
                        .truncating()
                        .style(header_style),
                )?;
                if cfg.shows_hunk() {
                    let actions_row = Stack::row(0.0)
                        .gap_step(SpacingStep::Xs)
                        .align(AlignSpec::Center)
                        .shrink(0.0);
                    ui.with_child("hunk-actions", actions_row, |ui| {
                        if cfg.allow_accept {
                            let label = cfg.accept_label.map(str::to_owned).unwrap_or_else(|| {
                                hunk_label(&strings.diff_accept_hunk, hunk_index)
                            });
                            let btn = ui.child(
                                "accept",
                                action_button(
                                    Button::new(label)
                                        .kind(ButtonKind::Subtle)
                                        .size(ControlSize::Small)
                                        .disabled(disabled),
                                ),
                            )?;
                            targets
                                .actions
                                .push((btn, DiffActionTarget::HunkAccept(hunk_index)));
                        }
                        if cfg.allow_reject {
                            let label = cfg.reject_label.map(str::to_owned).unwrap_or_else(|| {
                                hunk_label(&strings.diff_reject_hunk, hunk_index)
                            });
                            let btn = ui.child(
                                "reject",
                                action_button(
                                    Button::new(label)
                                        .kind(ButtonKind::Subtle)
                                        .size(ControlSize::Small)
                                        .disabled(disabled),
                                ),
                            )?;
                            targets
                                .actions
                                .push((btn, DiffActionTarget::HunkReject(hunk_index)));
                        }
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
        }
        match layout {
            DiffLayout::Unified => {
                for (line_index, line) in hunk.lines.iter().enumerate() {
                    mount_line(
                        ui,
                        strings,
                        hunk_index,
                        line_index,
                        line,
                        DiffLineNumbers::Both,
                        disabled,
                        cfg,
                        cfg.shows_line(),
                        targets,
                    )?;
                }
            }
            DiffLayout::Split => {
                let split_row = Stack::bar(0.0)
                    .gap_step(SpacingStep::Sm)
                    .align(AlignSpec::Start)
                    .min_width(LengthSpec::Px(0.0))
                    .with_layout(|style| {
                        style.allow_shrink = true;
                        style.overflow_x = OverflowSpec::Hidden;
                    });
                ui.with_child("split", split_row, |ui| {
                    mount_split_column(
                        ui, strings, hunk_index, hunk, disabled, cfg, true, targets,
                    )?;
                    mount_split_column(
                        ui, strings, hunk_index, hunk, disabled, cfg, false, targets,
                    )?;
                    Ok(())
                })?;
            }
        }
        Ok(())
    })?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn mount_split_column(
    ui: &mut nana_ui_runtime::AssemblyScope<'_>,
    strings: &nana_ui_core::FrameworkStrings,
    hunk_index: usize,
    hunk: &DiffHunk,
    disabled: bool,
    cfg: &DiffActionConfig<'_>,
    old_side: bool,
    targets: &mut DiffTargets,
) -> Result<(), FrameworkError> {
    let column = Stack::column(0.0).with_layout(|style| {
        style.align_items = AlignSpec::Stretch;
        // Zero basis with equal grow enforces a 50/50 split regardless of line lengths.
        style.width = Some(LengthSpec::Px(0.0));
        style.flex_grow = Some(1.0);
        style.flex_shrink = Some(1.0);
        style.min_width = Some(LengthSpec::Px(0.0));
        style.allow_shrink = true;
        style.overflow_x = OverflowSpec::Hidden;
    });
    ui.with_child(if old_side { "old" } else { "new" }, column, |ui| {
        for (line_index, line) in hunk.lines.iter().enumerate() {
            let show = match line.kind {
                DiffLineKind::Context => true,
                DiffLineKind::Removed => old_side,
                DiffLineKind::Added => !old_side,
            };
            if show {
                let show_line_actions = cfg.shows_line()
                    && match line.kind {
                        DiffLineKind::Context => false,
                        DiffLineKind::Removed => old_side,
                        DiffLineKind::Added => !old_side,
                    };
                let line_numbers = if old_side {
                    DiffLineNumbers::OldOnly
                } else {
                    DiffLineNumbers::NewOnly
                };
                mount_line(
                    ui,
                    strings,
                    hunk_index,
                    line_index,
                    line,
                    line_numbers,
                    disabled,
                    cfg,
                    show_line_actions,
                    targets,
                )?;
            } else if matches!(line.kind, DiffLineKind::Added | DiffLineKind::Removed) {
                let mut pad_style = split_spacer_style();
                {
                    let style = Arc::make_mut(&mut pad_style.layout);
                    style.width = Some(LengthSpec::Fill);
                    style.min_width = Some(LengthSpec::Px(0.0));
                    style.min_height = Some(LengthSpec::Px(20.0));
                }
                ui.child(format!("pad-{line_index}"), Text::new(" ").style(pad_style))?;
            }
        }
        Ok(())
    })?;
    Ok(())
}

/// Between the parts of a line, its actions included.
const LINE_GAP: f32 = 8.0;
/// Between a line's action and the edges of its line.
const LINE_ACTION_INSET: f32 = 2.0;

#[derive(Clone, Copy)]
enum DiffLineNumbers {
    Both,
    OldOnly,
    NewOnly,
}

#[allow(clippy::too_many_arguments)]
fn mount_line(
    ui: &mut nana_ui_runtime::AssemblyScope<'_>,
    strings: &nana_ui_core::FrameworkStrings,
    hunk_index: usize,
    line_index: usize,
    line: &DiffLine,
    line_numbers: DiffLineNumbers,
    disabled: bool,
    cfg: &DiffActionConfig<'_>,
    show_actions: bool,
    targets: &mut DiffTargets,
) -> Result<(), FrameworkError> {
    let mut row = line_style(line.kind);
    {
        let style = Arc::make_mut(&mut row.layout);
        style.direction = Some(FlexDirection::Row);
        style.align_items = AlignSpec::Center;
        style.gap = Some(LengthSpec::Px(LINE_GAP));
        style.width = Some(LengthSpec::Fill);
        style.min_width = Some(LengthSpec::Px(0.0));
        style.allow_shrink = true;
        style.overflow_x = OverflowSpec::Hidden;
        style.min_height = Some(LengthSpec::Px(20.0));
    }
    let show_actions = show_actions && !matches!(line.kind, DiffLineKind::Context);
    let mut line_stack = Stack::column(0.0).style(row);
    if show_actions && cfg.line_actions_on_hover {
        line_stack = line_stack.hittable();
    }
    let mut actions = None;
    let line_row = ui.with_child(format!("line-{line_index}"), line_stack, |ui| {
        let old = line.old_number.map(|n| n.to_string()).unwrap_or_default();
        let new = line.new_number.map(|n| n.to_string()).unwrap_or_default();
        match line_numbers {
            DiffLineNumbers::Both => {
                ui.child("old-no", Text::new(old).style(fixed_muted_text()))?;
                ui.child("new-no", Text::new(new).style(fixed_muted_text()))?;
            }
            DiffLineNumbers::OldOnly => {
                ui.child("old-no", Text::new(old).style(fixed_muted_text()))?;
            }
            DiffLineNumbers::NewOnly => {
                ui.child("new-no", Text::new(new).style(fixed_muted_text()))?;
            }
        }
        let marker = match line.kind {
            DiffLineKind::Added => "+",
            DiffLineKind::Removed => "-",
            DiffLineKind::Context => " ",
        };
        let mut mark = Text::new(marker);
        Arc::make_mut(&mut mark.style.layout).flex_shrink = Some(0.0);
        ui.child("mark", mark)?;
        let mut text_view = Text::new(line.text.as_ref()).truncating();
        {
            let layout = Arc::make_mut(&mut text_view.style.layout);
            layout.flex_grow = Some(1.0);
            layout.flex_shrink = Some(1.0);
            layout.min_width = Some(LengthSpec::Px(0.0));
            layout.allow_shrink = true;
            layout.overflow_x = OverflowSpec::Hidden;
        }
        ui.child("text", text_view)?;
        if !show_actions {
            return Ok(());
        }
        if cfg.line_actions_on_hover {
            actions = Some(ui.with_child("line-actions", DiffLineActions::new(), |ui| {
                mount_line_actions(ui, strings, hunk_index, line_index, disabled, cfg, targets)
            })?);
            Ok(())
        } else {
            mount_line_actions(ui, strings, hunk_index, line_index, disabled, cfg, targets)
        }
    })?;
    targets
        .reveals
        .extend(actions.map(|actions| (line_row, actions)));
    Ok(())
}

fn mount_line_actions(
    ui: &mut nana_ui_runtime::AssemblyScope<'_>,
    strings: &nana_ui_core::FrameworkStrings,
    hunk_index: usize,
    line_index: usize,
    disabled: bool,
    cfg: &DiffActionConfig<'_>,
    targets: &mut DiffTargets,
) -> Result<(), FrameworkError> {
    if cfg.allow_accept {
        let label = cfg
            .accept_label
            .map(str::to_owned)
            .unwrap_or_else(|| line_label(&strings.diff_accept_line, hunk_index, line_index));
        let btn = ui.child("line-accept", line_action_button(label, disabled))?;
        targets
            .actions
            .push((btn, DiffActionTarget::LineAccept(hunk_index, line_index)));
    }
    if cfg.allow_reject {
        let label = cfg
            .reject_label
            .map(str::to_owned)
            .unwrap_or_else(|| line_label(&strings.diff_reject_line, hunk_index, line_index));
        let btn = ui.child("line-reject", line_action_button(label, disabled))?;
        targets
            .actions
            .push((btn, DiffActionTarget::LineReject(hunk_index, line_index)));
    }
    Ok(())
}

fn action_button(mut button: Button) -> Button {
    let layout = Arc::make_mut(&mut button.style.layout);
    layout.flex_shrink = Some(0.0);
    button
}

/// A line's action stands on the tint of its line, so it brings its own fill
/// and edge.
fn line_action_button(label: String, disabled: bool) -> Button {
    let mut button = action_button(
        Button::tool(label)
            .kind(ButtonKind::Subtle)
            .disabled(disabled),
    );
    button.style = button
        .style
        .border(SemanticColorRole::Border, nana_ui_core::HAIRLINE);
    let layout = Arc::make_mut(&mut button.style.layout);
    layout.margin_top = Some(LengthSpec::Px(LINE_ACTION_INSET));
    layout.margin_bottom = Some(LengthSpec::Px(LINE_ACTION_INSET));
    button
}

fn fixed_muted_text() -> NodeStyle {
    let mut style = muted_text();
    Arc::make_mut(&mut style.layout).flex_shrink = Some(0.0);
    style
}

fn line_style(kind: DiffLineKind) -> NodeStyle {
    match kind {
        DiffLineKind::Added => NodeStyle::default().surface_mix(
            nana_ui_core::SemanticColorMix::alpha(SemanticColorRole::Success, 0.14),
        ),
        DiffLineKind::Removed => NodeStyle::default().surface_mix(
            nana_ui_core::SemanticColorMix::alpha(SemanticColorRole::Danger, 0.14),
        ),
        DiffLineKind::Context => NodeStyle::default(),
    }
}

fn split_spacer_style() -> NodeStyle {
    NodeStyle::default().surface_mix(nana_ui_core::SemanticColorMix::alpha(
        SemanticColorRole::Muted,
        0.06,
    ))
}

fn muted_text() -> NodeStyle {
    let mut style = NodeStyle::default();
    style.set_foreground(Some(SemanticColorRole::Muted));
    style
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_runtime::__framework::test_input::{Gesture, KeyFixture, TestInput};
    use nana_ui_runtime::{DocumentId, InputModifiers, LayoutViewport};
    use std::sync::{Arc, Mutex};

    /// A diff the application lays out itself starts right at its first line.
    #[test]
    fn a_bare_diff_starts_at_its_first_line() {
        let mut cx = AppContext::new();
        let hunk = DiffHunk::new("", [DiffLine::added(1, "a")]);
        let bare = cx
            .create_component(
                document(),
                DiffView::new([hunk])
                    .review_actions(DiffReviewActions::LineOnly)
                    .accept_label("Comment")
                    .layout_toolbar(false),
            )
            .unwrap();
        DiffView::assemble(&mut cx, bare).unwrap();
        cx.layout_document(document(), LayoutViewport::new(400.0, 300.0))
            .unwrap();
        let toolbar = cx.world().framework_strings().diff_unified.clone();
        assert!(find_labeled_button(&cx, bare.stable_id(), &toolbar).is_none());
        assert!(find_labeled_button(&cx, bare.stable_id(), "Comment").is_some());
        let text = find_labeled_button(&cx, bare.stable_id(), "a").unwrap();
        let top = cx.world().layout_box(text).unwrap().y;
        assert!(top < 30.0, "first line at {top}");
    }

    fn document() -> DocumentId {
        DocumentId::new(1).unwrap()
    }

    fn sample_hunks() -> Arc<[DiffHunk]> {
        Arc::from([DiffHunk::new(
            "@@ -1,2 +1,2 @@",
            vec![
                DiffLine::context(1, 1, "fn main() {"),
                DiffLine::removed(2, "    let x = 1;"),
                DiffLine::added(2, "    let x = 2;"),
            ],
        )])
    }

    /// A hunk and the columns of a split hunk are blocks: every line row,
    /// its highlight with it, fills the hunk (or its column) and the hunk
    /// fills the body, while hunk review buttons sit horizontally and
    /// right-aligned on the hunk header row.
    #[test]
    fn line_rows_fill_the_hunk_and_hunk_actions_are_horizontal_right_aligned() {
        for layout in [DiffLayout::Unified, DiffLayout::Split] {
            let mut context = AppContext::new();
            let diff = context
                .create_component(document(), DiffView::new(sample_hunks()).layout(layout))
                .unwrap();
            assert!(DiffView::assemble(&mut context, diff).unwrap());
            context
                .layout_document(document(), LayoutViewport::new(480.0, 240.0))
                .unwrap();
            let world = context.world();
            let accept_id =
                find_labeled_button(&context, diff.stable_id(), "接受块0").expect("hunk accept");
            let reject_id =
                find_labeled_button(&context, diff.stable_id(), "拒绝块0").expect("hunk reject");
            let actions_id = world.parent_id(accept_id).expect("hunk-actions row");
            assert_eq!(world.parent_id(reject_id), Some(actions_id));
            let header_row_id = world.parent_id(actions_id).expect("header-row");
            let hunk_id = world.parent_id(header_row_id).expect("the hunk");
            let body_content_id = world.parent_id(hunk_id).expect("the body");
            let (accept, reject, header_row, hunk, body_content) = (
                world.layout_box(accept_id).unwrap(),
                world.layout_box(reject_id).unwrap(),
                world.layout_box(header_row_id).unwrap(),
                world.layout_box(hunk_id).unwrap(),
                world.layout_box(body_content_id).unwrap(),
            );
            let inset = nana_ui_core::space::MD;
            assert!(
                (hunk.width - body_content.width).abs() < 0.01,
                "{layout:?}: the hunk {hunk:?} fills the body {body_content:?}"
            );
            assert!(
                (accept.y - reject.y).abs() < 0.01 && reject.x > accept.x,
                "{layout:?}: hunk actions {accept:?} and {reject:?} must be laid out horizontally"
            );
            assert!(
                (reject.right() - header_row.right()).abs() < 0.01
                    && accept.x > header_row.x
                    && accept.width < hunk.width / 2.0
                    && accept.width > 0.0,
                "{layout:?}: hunk actions must be right-aligned in header row {header_row:?}"
            );
            for label in ["接受行0.1", "接受行0.2"] {
                let button =
                    find_labeled_button(&context, diff.stable_id(), label).expect("line accept");
                let row_id = world.parent_id(button).expect("the line row");
                let row = world.layout_box(row_id).unwrap();
                let column = world
                    .layout_box(world.parent_id(row_id).expect("the line's block"))
                    .unwrap();
                let content = column.width
                    - if layout == DiffLayout::Unified {
                        2.0 * inset
                    } else {
                        0.0
                    };
                assert!(
                    (row.width - content).abs() < 0.01 && row.width > hunk.width / 3.0,
                    "{layout:?} {label}: the line {row:?} fills its block {column:?}"
                );
            }
        }
    }

    #[test]
    fn hunk_and_line_actions_emit_requests_without_mutating_hunks() {
        let mut context = AppContext::new();
        let diff = context
            .create_component(document(), DiffView::new(sample_hunks()))
            .unwrap();
        assert!(DiffView::assemble(&mut context, diff).unwrap());
        context
            .layout_document(document(), LayoutViewport::new(480.0, 240.0))
            .unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&events);
        context
            .on(diff, move |_, event: &DiffEvent, _| {
                log.lock().unwrap().push(event.clone());
            })
            .unwrap();

        let hunk_accept =
            find_labeled_button(&context, diff.stable_id(), "接受块0").expect("hunk accept");
        assert!(context.activate_node(hunk_accept).unwrap());
        let hunks_after = context.read(diff, |view| Arc::clone(&view.hunks)).unwrap();
        assert_eq!(hunks_after.len(), 1);
        let log = events.lock().unwrap();
        assert!(matches!(
            log.first(),
            Some(DiffEvent::HunkAccepted { hunk: 0 })
        ));
    }

    #[test]
    fn split_layout_shows_line_actions_on_the_added_column() {
        let mut context = AppContext::new();
        let diff = context
            .create_component(
                document(),
                DiffView::new(sample_hunks()).layout(DiffLayout::Split),
            )
            .unwrap();
        assert!(DiffView::assemble(&mut context, diff).unwrap());
        assert!(
            find_labeled_button(&context, diff.stable_id(), "接受行0.2").is_some(),
            "added lines live on the new column and must keep accept/reject"
        );
        assert!(find_labeled_button(&context, diff.stable_id(), "接受行0.1").is_some());
        assert!(find_labeled_button(&context, diff.stable_id(), "接受行0.0").is_none());
    }

    #[test]
    fn read_only_review_has_no_actions_and_tints_changed_lines() {
        let mut context = AppContext::new();
        let diff = context
            .create_component(
                document(),
                DiffView::new(sample_hunks()).review_actions(false),
            )
            .unwrap();
        assert!(DiffView::assemble(&mut context, diff).unwrap());
        for label in ["接受块0", "拒绝块0", "接受行0.1", "接受行0.2"] {
            assert!(find_labeled_button(&context, diff.stable_id(), label).is_none());
        }
        let added = find_labeled_button(&context, diff.stable_id(), "    let x = 2;")
            .and_then(|text| context.world().node(text).and_then(|node| node.parent))
            .expect("added line row");
        assert!(
            context.world().node_style(added).is_some_and(|style| style
                .interaction
                .base
                .background_mix
                .is_some()),
            "an added line keeps its success wash"
        );
    }

    #[test]
    fn hunk_only_mode_and_reject_only_config_work_in_unified_and_split() {
        let hunks = Arc::from([
            DiffHunk::new(
                "@@ -1,2 +1,2 @@",
                vec![
                    DiffLine::removed(
                        1,
                        "    let very_long_left_side_identifier = calculate_something_very_long_here(alpha, beta, gamma);",
                    ),
                    DiffLine::added(1, "    let x = 2;"),
                ],
            ),
            DiffHunk::new(
                "@@ -10,1 +10,1 @@",
                vec![DiffLine::added(10, "    let second_hunk = true;")],
            ),
        ]);

        for layout in [DiffLayout::Unified, DiffLayout::Split] {
            let mut context = AppContext::new();
            let diff = context
                .create_component(
                    document(),
                    DiffView::new(Arc::clone(&hunks))
                        .layout(layout)
                        .review_actions(DiffReviewActions::HunkOnly)
                        .allow_accept(false)
                        .allow_reject(true)
                        .reject_label("Discard"),
                )
                .unwrap();
            assert!(DiffView::assemble(&mut context, diff).unwrap());
            context
                .layout_document(document(), LayoutViewport::new(420.0, 280.0))
                .unwrap();

            assert!(find_labeled_button(&context, diff.stable_id(), "接受块0").is_none());
            assert!(find_labeled_button(&context, diff.stable_id(), "拒绝块0").is_none());
            assert!(find_labeled_button(&context, diff.stable_id(), "接受行0.0").is_none());
            assert!(find_labeled_button(&context, diff.stable_id(), "拒绝行0.0").is_none());

            let mut discards = Vec::new();
            let mut stack = vec![diff.stable_id()];
            while let Some(id) = stack.pop() {
                if let Some(node) = context.world().node(id) {
                    stack.extend(node.children.iter().rev().copied());
                }
                if context.world().text(id) == Some("Discard") {
                    discards.push(id);
                }
            }
            assert_eq!(
                discards.len(),
                2,
                "{layout:?}: expected one Discard button per hunk"
            );

            let events = Arc::new(Mutex::new(Vec::new()));
            let log = Arc::clone(&events);
            context
                .on(diff, move |_, event: &DiffEvent, _| {
                    log.lock().unwrap().push(event.clone());
                })
                .unwrap();
            assert!(context.activate_node(discards[1]).unwrap());
            assert_eq!(
                *events.lock().unwrap(),
                vec![DiffEvent::HunkRejected { hunk: 1 }],
                "{layout:?}: second hunk Discard must emit HunkRejected {{ hunk: 1 }}"
            );

            if layout == DiffLayout::Split {
                let world = context.world();
                let left_text = find_labeled_button(
                    &context,
                    diff.stable_id(),
                    "    let very_long_left_side_identifier = calculate_something_very_long_here(alpha, beta, gamma);",
                )
                .expect("left text");
                let left_row = world.parent_id(left_text).unwrap();
                let left_col = world.parent_id(left_row).unwrap();
                let split_row = world.parent_id(left_col).unwrap();
                let split_children = &world.node(split_row).unwrap().children;
                assert_eq!(split_children.len(), 2);
                let right_col = split_children[1];
                let left_box = world.layout_box(left_col).unwrap();
                let right_box = world.layout_box(right_col).unwrap();
                let split_box = world.layout_box(split_row).unwrap();
                assert!(
                    (left_box.width - right_box.width).abs() < 0.5,
                    "split columns must be 50/50 even with asymmetric long lines: left={left_box:?} right={right_box:?}"
                );
                assert!(
                    left_box.right() <= right_box.x + 0.01,
                    "left column {left_box:?} must not overlap right column {right_box:?}"
                );
                assert!(
                    right_box.right() <= split_box.right() + 0.01,
                    "right column {right_box:?} must fit inside split row {split_box:?}"
                );
                let left_style = world.node_style(left_col).unwrap();
                assert_eq!(left_style.layout.min_width, Some(LengthSpec::Px(0.0)));
                assert!(left_style.layout.allow_shrink);
                assert_eq!(left_style.layout.overflow_x, OverflowSpec::Hidden);

                let hunk_id = world.parent_id(split_row).unwrap();
                let hunk_box = world.layout_box(hunk_id).unwrap();
                let header_row_id = world.node(hunk_id).unwrap().children[0];
                let header_row_box = world.layout_box(header_row_id).unwrap();
                assert!(
                    header_row_box.height <= 48.0,
                    "split hunk header row must stay compact, got {header_row_box:?}"
                );
                assert!(
                    split_box.bottom() <= hunk_box.bottom() + 0.01,
                    "split row {split_box:?} must not overflow hunk {hunk_box:?}"
                );
                let left_row_children = &world.node(left_row).unwrap().children;
                assert_eq!(
                    left_row_children.len(),
                    3,
                    "left split line must render single line-number column + mark + text"
                );
                assert_eq!(world.text(left_row_children[0]), Some("1"));
                assert_eq!(world.text(left_row_children[1]), Some("-"));
                let right_children = &world.node(right_col).unwrap().children;
                let right_pad_id = right_children[0];
                assert_eq!(world.text(right_pad_id), Some(" "));
                assert_eq!(
                    world
                        .node_style(right_pad_id)
                        .and_then(|s| s.interaction.base.background_mix),
                    Some(nana_ui_core::SemanticColorMix::alpha(
                        SemanticColorRole::Muted,
                        0.06,
                    )),
                    "opposite-side split spacer must use neutral muted tint, not diff red/green"
                );
                let right_added_id = right_children[1];
                let right_added_children = &world.node(right_added_id).unwrap().children;
                assert_eq!(
                    right_added_children.len(),
                    3,
                    "right split line must render single line-number column + mark + text"
                );
                assert_eq!(world.text(right_added_children[0]), Some("1"));
                assert_eq!(world.text(right_added_children[1]), Some("+"));
            }
        }
    }

    fn hover_fixture(diff: DiffView) -> (AppContext, Entity<DiffView>) {
        let mut context = AppContext::new();
        let diff = context.create_component(document(), diff).unwrap();
        assert!(DiffView::assemble(&mut context, diff).unwrap());
        settle(&mut context);
        (context, diff)
    }

    fn settle(context: &mut AppContext) {
        context
            .layout_document(document(), LayoutViewport::new(640.0, 240.0))
            .unwrap();
        context.rebuild_hit_test(document());
    }

    /// Moves the pointer to `at` as a host would: hit test, then hover.
    fn point_at(context: &mut AppContext, at: Option<(f32, f32)>) {
        let target = at.and_then(|(x, y)| context.pointer_target(document(), x, y));
        context.set_pointer_hover(document(), 1, target).unwrap();
        settle(context);
    }

    /// The opacity `id` is drawn at: its own times its ancestors'.
    fn drawn_opacity(context: &AppContext, id: StableNodeId) -> f32 {
        let world = context.world();
        std::iter::successors(Some(id), |&id| world.parent_id(id))
            .filter_map(|id| world.node_style(id)?.layout.opacity)
            .product()
    }

    fn tab(context: &mut AppContext, input: &mut TestInput) -> Option<StableNodeId> {
        input
            .dispatch(
                context,
                document(),
                &Gesture::from(KeyFixture {
                    pressed: true,
                    key: "Tab".into(),
                    text: None,
                    code: "Tab".into(),
                    repeat: false,
                    modifiers: InputModifiers::default(),
                }),
            )
            .unwrap();
        settle(context);
        context.world().focused(document())
    }

    #[test]
    fn line_actions_on_hover_follow_the_pointer_without_moving_the_line() {
        for layout in [DiffLayout::Unified, DiffLayout::Split] {
            let view = || DiffView::new(sample_hunks()).layout(layout);
            let button = |context: &AppContext, diff: Entity<DiffView>, label| {
                find_labeled_button(context, diff.stable_id(), label).unwrap()
            };
            let (shown, shown_diff) = hover_fixture(view());
            let (mut context, diff) = hover_fixture(view().line_actions_on_hover(true));
            let first = button(&context, diff, "接受行0.1");
            let second = button(&context, diff, "接受行0.2");
            let hunk = button(&context, diff, "接受块0");

            for label in ["接受行0.1", "拒绝行0.1", "接受行0.2", "拒绝行0.2"] {
                let (always, hidden) = (
                    button(&shown, shown_diff, label),
                    button(&context, diff, label),
                );
                assert_eq!(drawn_opacity(&shown, always), 1.0, "shown by default");
                assert_eq!(drawn_opacity(&context, hidden), 0.0);
                assert_eq!(
                    context.world().layout_box(hidden),
                    shown.world().layout_box(always),
                    "{layout:?}: put-away actions keep their place"
                );
            }
            assert_eq!(drawn_opacity(&context, hunk), 1.0);

            let place = context.world().layout_box(first).unwrap();
            let line = context
                .world()
                .node(first)
                .and_then(|node| node.parent)
                .and_then(|actions| context.world().parent_id(actions))
                .and_then(|line| context.world().layout_box(line))
                .unwrap();
            point_at(&mut context, Some((line.x + 4.0, line.y + 4.0)));
            assert_eq!(drawn_opacity(&context, first), 1.0);
            assert_eq!(drawn_opacity(&context, second), 0.0, "only that line");
            assert_eq!(context.world().layout_box(first), Some(place));

            let onto = |place: nana_ui_runtime::LayoutBox| {
                Some((place.x + place.width / 2.0, place.y + place.height / 2.0))
            };
            point_at(&mut context, onto(place));
            assert_eq!(drawn_opacity(&context, first), 1.0, "on the button itself");

            let next = context.world().layout_box(second).unwrap();
            point_at(&mut context, onto(next));
            assert_eq!(drawn_opacity(&context, first), 0.0);
            assert_eq!(drawn_opacity(&context, second), 1.0);

            // New hunks under a resting pointer keep what it revealed.
            context
                .update_component(diff, |view, _| view.hunks = sample_hunks())
                .unwrap();
            DiffView::assemble(&mut context, diff).unwrap();
            settle(&mut context);
            assert_eq!(drawn_opacity(&context, second), 1.0);

            point_at(&mut context, None);
            assert_eq!(drawn_opacity(&context, second), 0.0);
        }
    }

    #[test]
    fn put_away_line_actions_are_reached_by_tab_and_assistive_technology() {
        let (mut context, diff) =
            hover_fixture(DiffView::new(sample_hunks()).line_actions_on_hover(true));
        let events = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&events);
        context
            .on(diff, move |_, event: &DiffEvent, _| {
                log.lock().unwrap().push(event.clone());
            })
            .unwrap();
        let accept = find_labeled_button(&context, diff.stable_id(), "接受行0.1").unwrap();
        let next = find_labeled_button(&context, diff.stable_id(), "接受行0.2").unwrap();

        let exposed = context
            .world()
            .project_accessibility(document())
            .into_iter()
            .find(|node| node.id == accept)
            .expect("a put-away action stays in the accessibility tree");
        assert!(!exposed.disabled);
        assert!(context.activate_node(accept).unwrap());
        assert_eq!(
            events.lock().unwrap().drain(..).collect::<Vec<_>>(),
            [DiffEvent::LineAccepted { hunk: 0, line: 1 }]
        );

        let mut input = TestInput::default();
        assert!(
            (0..12).any(|_| tab(&mut context, &mut input) == Some(accept)),
            "Tab reaches a put-away action"
        );
        assert_eq!(drawn_opacity(&context, accept), 1.0);
        assert_eq!(drawn_opacity(&context, next), 0.0);
        assert!((0..4).any(|_| tab(&mut context, &mut input) == Some(next)));
        assert_eq!(drawn_opacity(&context, accept), 0.0);
        assert_eq!(drawn_opacity(&context, next), 1.0);
    }

    #[test]
    fn removed_and_added_lines_that_look_like_file_headers_stay_in_their_hunk() {
        let hunks = DiffHunk::parse_unified(
            "diff --git a/q.sql b/q.sql\n--- a/q.sql\n+++ b/q.sql\n@@ -1,3 +1,3 @@\n select 1;\n--- old note\n+++ counter\n select 2;\n@@ -9 +9 @@\n-a\n+b\n",
        );
        let texts: Vec<Vec<&str>> = hunks
            .iter()
            .map(|hunk| hunk.lines.iter().map(|line| line.text.as_ref()).collect())
            .collect();
        assert_eq!(
            texts,
            [
                vec!["select 1;", "-- old note", "++ counter", "select 2;"],
                vec!["a", "b"]
            ]
        );
    }

    #[test]
    fn unified_patch_parses_headers_hunks_crlf_and_no_newline_markers() {
        let patch = concat!(
            "diff --git a/src/lib.rs b/src/lib.rs\r\n",
            "index 1111111..2222222 100644\r\n",
            "--- a/src/lib.rs\r\n",
            "+++ b/src/lib.rs\r\n",
            "@@ -10,3 +10,3 @@ fn demo()\r\n",
            " line1\r\n",
            "-old\r\n",
            "\\ No newline at end of file\r\n",
            "+new\r\n",
        );
        let hunks = DiffHunk::parse_unified(patch);
        assert_eq!(hunks.len(), 1);
        assert_eq!(&*hunks[0].header, "@@ -10,3 +10,3 @@ fn demo()");
        assert_eq!(hunks[0].lines.len(), 3);
        assert_eq!(hunks[0].lines[0], DiffLine::context(10, 10, "line1"));
        assert_eq!(hunks[0].lines[1], DiffLine::removed(11, "old"));
        assert_eq!(hunks[0].lines[2], DiffLine::added(11, "new"));
    }
}
