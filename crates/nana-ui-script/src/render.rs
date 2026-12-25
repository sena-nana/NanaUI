//! Builds views from template blocks, with the framework's public view
//! functions only.

use std::sync::Arc;
use std::time::Duration;

use nana_ui_runtime::view::{
    AnyView, IntoView, Presence, Signal, Transition, computed, dynamic, each, on_cleanup, on_mount,
    signal,
};
use nana_ui_widgets::view::each_virtual;

use crate::bind::Element;
use crate::engine::Entry;
use crate::ir::{Control, Motion, Node, Source, Window, WindowOf};
use crate::script::{Level, ScriptId};
use crate::value::Value;

/// `v-if` slots count drops above this (`BRANCHES` in `js/scopes.js`).
const BRANCHES: u64 = 4096;

/// One open block: what its nodes read their slots from.
#[derive(Clone)]
pub(crate) struct Scope {
    pub script: ScriptId,
    pub epoch: u32,
    pub id: u32,
    pub template: Arc<str>,
    pub slots: Arc<[Signal<Value>]>,
}

pub(crate) fn root(script: ScriptId) -> Vec<AnyView> {
    on_mount(move |cx| {
        if let Some(inner) = script.get() {
            inner.shown_in(cx);
        }
    });
    let epoch = script.get().map_or(0, |inner| inner.epoch());
    open(script, epoch, 0, 0, Value::Null)
}

/// Open `site` of the block `parent` and build it, in the current scope.
fn open(script: ScriptId, epoch: u32, parent: u32, site: u32, key: Value) -> Vec<AnyView> {
    let Some(inner) = script.get().filter(|inner| inner.epoch() == epoch) else {
        return Vec::new();
    };
    let (opened, said) = inner.ask(Entry::Open, &[parent.into(), site.into(), key]);
    let [id, Value::Text(template), block, values, rest @ ..] = opened.items() else {
        inner.apply(said);
        return Vec::new();
    };
    let (Some(id), Some(block)) = (id.index(), block.index()) else {
        return Vec::new();
    };
    let slots: Arc<[Signal<Value>]> = values.items().iter().cloned().map(signal).collect();
    inner.slots.borrow_mut().insert(id, Arc::clone(&slots));
    // Setup may have changed what the slots were just read from.
    inner.apply(said);
    on_cleanup(move || {
        if let Some(inner) = script.get().filter(|inner| inner.epoch() == epoch) {
            inner.slots.borrow_mut().remove(&id);
            inner.call(Entry::Close, &[id.into()]);
        }
    });
    let nodes = {
        let templates = inner.templates.borrow();
        templates
            .get(template)
            .and_then(|blocks| blocks.get(block as usize))
            .cloned()
    };
    let scope = Scope {
        script,
        epoch,
        id,
        template: Arc::clone(template),
        slots,
    };
    let views = nodes.map_or_else(Vec::new, |nodes| build(&scope, &nodes));
    if !rest.is_empty() {
        // After its children's, as `onMounted` runs.
        on_mount(move |_| {
            if let Some(inner) = script.get().filter(|inner| inner.epoch() == epoch) {
                inner.call(Entry::Mounted, &[id.into()]);
            }
        });
    }
    views
}

pub(crate) fn build(scope: &Scope, nodes: &[Node]) -> Vec<AnyView> {
    let mut views = Vec::with_capacity(nodes.len());
    for node in nodes {
        match node {
            Node::Open { site } => views.extend(scope.open(*site, Value::Null)),
            Node::Choice {
                slot,
                sites,
                keep,
                motion,
            } => views.push(choice(scope, *slot, sites, *keep, motion.as_deref())),
            Node::Rows {
                slot,
                site,
                window,
                motion,
            } => views.push(rows(
                scope,
                *slot,
                *site,
                window.as_ref(),
                motion.as_deref(),
            )),
            Node::Control(control) => views.extend(element(scope, control)),
        }
    }
    views
}

fn element(scope: &Scope, control: &Arc<Control>) -> Option<AnyView> {
    let given = control.spread.and_then(|at| Some((at, scope.slot(at)?)));
    let Some((at, slot)) = given.filter(|(_, slot)| slot.with_untracked(|v| *v != Value::Null))
    else {
        return plain(scope, control);
    };
    let merged = {
        let (scope, control) = (scope.clone(), Arc::clone(control));
        move || {
            let control = slot.with_untracked(|given| control.merged(at, given));
            plain(&scope, &Arc::new(control))
        }
    };
    let shape = move || slot.with(|given| given.get("s").clone());
    if slot.with_untracked(|given| *given.get("s") == Value::Null) {
        return merged();
    }
    Some(dynamic(shape, move |_: &Value| merged()).into_any())
}

/// `control` as it stands.
fn plain(scope: &Scope, control: &Arc<Control>) -> Option<AnyView> {
    let inner = scope.script.get()?;
    let view = (inner.controls.build)(&Element { scope, control });
    if view.is_none() {
        let (at, tag) = (&control.at, &control.tag);
        let what = format!("{at}: <{tag}> is not in this build's controls");
        inner.say(Level::Error, &what);
    }
    view
}

/// A value of a block that changes.
#[derive(Clone)]
pub(crate) struct Bound {
    slot: Signal<Value>,
    /// The attribute of a spread it is.
    name: Option<Arc<str>>,
}

impl Bound {
    pub fn with<R>(&self, read: impl FnOnce(&Value) -> R) -> R {
        self.slot.with(|value| match &self.name {
            Some(name) => read(value.get("a").get(name)),
            None => read(value),
        })
    }

    pub fn get(&self) -> Value {
        self.with(Value::clone)
    }
}

impl Scope {
    fn open(&self, site: u32, key: Value) -> Vec<AnyView> {
        open(self.script, self.epoch, self.id, site, key)
    }

    pub fn slot(&self, slot: u32) -> Option<Signal<Value>> {
        self.slots.get(slot as usize).copied()
    }

    /// `source` where it changes; a literal does not.
    pub fn bound(&self, source: &Source) -> Option<Bound> {
        let (slot, name) = match source {
            Source::Const(_) => return None,
            Source::Slot(slot) => (slot, None),
            Source::Given(slot, name) => (slot, Some(Arc::clone(name))),
        };
        let slot = self.slot(*slot)?;
        Some(Bound { slot, name })
    }
}

/// What a slot of a Rust component holds. `given` reaches the template as
/// the slot's properties.
pub(crate) fn slotted(scope: &Scope, nodes: &[Node], given: Value) -> Vec<AnyView> {
    match nodes {
        [Node::Open { site }] => scope.open(*site, given),
        nodes => build(scope, nodes),
    }
}

/// `classes` of the template's own style, as Vue's transitions name them,
/// else one of the framework's.
fn transition(scope: &Scope, motion: &Motion) -> Transition {
    let ms = |ms: f64| Duration::from_secs_f64(ms.clamp(0.0, 1e9) / 1000.0);
    let known = scope.script.get().map(|inner| {
        let known = inner.classes(&scope.template);
        let class = |part: &str| {
            let is = |name: &str| name.strip_prefix(&*motion.name) == Some(part);
            known.iter().find(|(name, _)| is(name)).map(|(_, c)| *c)
        };
        let half =
            |state: &str, active: &str| Some(Presence::of_classes(class(state)?, class(active)));
        let moving = class("-move").map(|class| Presence::of_classes(class, Some(class)));
        let found = [
            half("-enter-from", "-enter-active"),
            half("-leave-to", "-leave-active"),
        ];
        (found, moving)
    });
    let (found, moving) = known.unwrap_or_default();
    let mut made = Transition::new();
    let [enter, leave] = match found {
        [None, None] => {
            let time = Duration::from_millis(150);
            let far = 12.0;
            let half = Presence::new(time).opacity(0.0);
            let half = match &*motion.name {
                "slide-up" => half.translate(0.0, far),
                "slide-down" => half.translate(0.0, -far),
                "slide-left" => half.translate(far, 0.0),
                "slide-right" => half.translate(-far, 0.0),
                "scale" => half.scale(0.95),
                _ => half,
            };
            [Some(half), Some(half)]
        }
        found => found,
    };
    let timed = |half: Option<Presence>, own: Option<f64>| {
        half.map(|half| own.map_or(half, |own| half.lasting(ms(own))))
    };
    let (enter, leave) = (timed(enter, motion.enter), timed(leave, motion.leave));
    if let Some(enter) = enter {
        made = made.enter(enter);
    }
    if let Some(leave) = leave {
        made = made.leave(leave);
    }
    let still = |half: Option<Presence>| half.is_some_and(|half| !half.plays());
    if (still(enter) || still(leave))
        && motion.enter != Some(0.0)
        && motion.leave != Some(0.0)
        && let Some(inner) = scope.script.get()
    {
        let (at, name) = (&motion.at, &motion.name);
        let what = format!(
            "{at}: \"{name}\" shows nothing: it takes an opacity or a transform in \
             .{name}-enter-from and a `transition` of it in .{name}-enter-active"
        );
        inner.say(Level::Warn, &what);
    }
    let moves = motion.moves.map(ms);
    match moves.or(moving.map(|moving| moving.duration())) {
        Some(moves) if !moves.is_zero() => made.moves(moves),
        _ => made,
    }
}

fn choice(
    scope: &Scope,
    slot: u32,
    sites: &[u32],
    keep: Option<usize>,
    motion: Option<&Motion>,
) -> AnyView {
    let Some(shown) = scope.slot(slot) else {
        return ().into_any();
    };
    let scope = scope.clone();
    // A `<slot>` whose content cannot become another.
    if let Value::Bool(there) = shown.with_untracked(Value::clone) {
        let site = sites.first().filter(|_| there);
        return site.map_or_else(
            || ().into_any(),
            |site| scope.open(*site, Value::Null).into_any(),
        );
    }
    let number = |value: &Value| value.as_f64().unwrap_or(0.0) as u64;
    // With what is kept, the numbers that are not any more come after it.
    let first = move |value: &Value| match value {
        Value::List(all) => all.first().map_or(0, number),
        value => number(value),
    };
    let transition = motion.map(|motion| transition(&scope, motion));
    let sites: Box<[u32]> = sites.into();
    let mut view = dynamic(
        move || shown.with(first),
        move |shown: &u64| {
            let branch = (*shown % BRANCHES) as usize;
            let site = branch.checked_sub(1).and_then(|at| sites.get(at));
            site.map_or_else(Vec::new, |site| scope.open(*site, Value::Null))
        },
    );
    if let Some(keep) = keep {
        let dropped = move |key: &u64| {
            shown
                .with_untracked(|value| value.items().iter().skip(1).any(|one| number(one) == *key))
        };
        view = view.keep_alive_if(move |key| !dropped(key)).max(keep);
    }
    if let Some(transition) = transition {
        view = view.transition(transition);
    }
    view.into_any()
}

/// A `v-for` key: a JS number or string.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Number(u64),
    Text(Arc<str>),
}

impl Key {
    fn of(value: &Value) -> Option<Self> {
        match value {
            Value::Number(number) => Some(Self::Number(number.to_bits())),
            Value::Text(text) => Some(Self::Text(Arc::clone(text))),
            _ => None,
        }
    }

    fn value(self) -> Value {
        match self {
            Self::Number(bits) => Value::Number(f64::from_bits(bits)),
            Self::Text(text) => Value::Text(text),
        }
    }
}

fn rows(
    scope: &Scope,
    slot: u32,
    site: u32,
    window: Option<&WindowOf>,
    motion: Option<&Motion>,
) -> AnyView {
    let Some(keys) = scope.slot(slot) else {
        return ().into_any();
    };
    let keys = computed(move || {
        keys.with(|keys| {
            let keys = keys.items().iter();
            keys.filter_map(Key::of).collect::<Vec<_>>()
        })
    });
    let open = scope.clone();
    let row = move |key: Key| open.open(site, key.value());
    let Some(attrs) = window else {
        let list = each(keys, Key::clone, row);
        return match motion {
            Some(motion) => list.transition(transition(scope, motion)).into_any(),
            None => list.into_any(),
        };
    };
    let list = move |window: &Window| {
        let mut list = each_virtual(keys, Key::clone, window.row_height, row.clone());
        if let Some(height) = window.height {
            list = list.height(height);
        }
        if let Some(width) = window.width {
            list = list.width(width);
        }
        if let Some(overscan) = window.overscan {
            list = list.overscan(overscan);
        }
        if window.measured {
            list = list.measured();
        }
        if window.grow {
            list = list.grow();
        }
        list.into_any()
    };
    let (attrs, scope) = (Arc::clone(attrs), scope.clone());
    let fixed = attrs
        .iter()
        .all(|(_, value)| matches!(value, Source::Const(_)));
    let now = move || {
        let now = attrs.iter().map(|(name, source)| {
            let bound = scope.bound(source).map(|bound| bound.get());
            let value = bound.unwrap_or_else(|| match source {
                Source::Const(value) => value.clone(),
                _ => Value::Null,
            });
            (Arc::clone(name), value)
        });
        Window::of(&now.collect::<Vec<_>>())
    };
    if fixed {
        return list(&now());
    }
    // The list is made for its measures: others make another.
    dynamic(now, list).into_any()
}
