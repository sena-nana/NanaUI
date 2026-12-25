//! A running script and what it asks of its host.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use nana_ui_core::{Icon, LayoutStyle};
use nana_ui_runtime::view::{
    AnyView, Class, IntoView, Signal, Task, dynamic, report_error, signal, spawn_local,
};

use crate::bind::Controls;
use crate::clock::sleep;
use crate::css::Css;
use crate::engine::{Engine, Entry};
use crate::ir::{self, Templates};
use crate::render;
use crate::styles::{Change, Styles};
use crate::value::Value;

/// What `js/compile.mjs` wrote.
#[derive(Clone, PartialEq, Eq)]
pub struct Bundle {
    /// `vue` and other packages, when they are apart (development).
    pub vendor: Cow<'static, str>,
    pub scripts: Cow<'static, str>,
    pub templates: Cow<'static, str>,
    /// `manifest.json`, for `Script::reload` to see edited styles in. Empty
    /// in a release build.
    pub styles: Cow<'static, str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Heap of the JS engine, in bytes.
    pub memory: usize,
    /// How long one call into JS may run on the UI thread before it is
    /// stopped with an error.
    pub call: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            memory: 256 << 20,
            call: Duration::from_secs(2),
        }
    }
}

/// Why a script did not start or reload.
#[derive(Debug, Clone)]
pub struct ScriptError(pub(crate) String);

impl fmt::Display for ScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ScriptError {}

/// What [`Script::reload`] kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reloaded {
    Unchanged,
    /// Only styles changed (needs the `dev` feature): every component
    /// instance stayed, and mounted elements too unless what they are built
    /// with changed, such as a class or a `transition`.
    Styles,
    /// Only templates changed: every component instance stayed.
    Templates,
    /// The scripts ran again; `ref`s that are data were put back by name.
    Scripts,
}

type Answer = Pin<Box<dyn Future<Output = Result<Value, String>>>>;
type Capability = Box<dyn Fn(Value) -> Answer>;
type Hear = Box<dyn Fn(Level, &str)>;

pub struct ScriptBuilder {
    bundle: Bundle,
    controls: Controls,
    limits: Limits,
    capabilities: HashMap<String, Capability>,
    hear: Option<Hear>,
}

impl ScriptBuilder {
    /// Let scripts call `invoke(name, args)`. The future runs on the UI
    /// thread; blocking work goes to `spawn_blocking`.
    pub fn capability<F>(mut self, name: &str, run: impl Fn(Value) -> F + 'static) -> Self
    where
        F: Future<Output = Result<Value, String>> + 'static,
    {
        let run: Capability = Box::new(move |args| Box::pin(run(args)));
        self.capabilities.insert(name.to_owned(), run);
        self
    }

    /// Let templates and data name `icon`, as in `<Icon icon="heart">`. The
    /// framework's own icons (`search`, `settings`, …) have their names
    /// already; what is not named here is not linked. The scripts of one
    /// thread share the names.
    pub fn icon(self, name: &str, icon: Icon) -> Self {
        crate::bind::name_icon(name, icon);
        self
    }

    /// Hear `console` and script errors. Without this, errors go to
    /// [`report_error`] and the rest is dropped.
    pub fn on_message(mut self, hear: impl Fn(Level, &str) + 'static) -> Self {
        self.hear = Some(Box::new(hear));
        self
    }

    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Run the entry script.
    pub fn start(self) -> Result<Script, ScriptError> {
        let (engine, templates, said) = boot(&self.bundle, self.limits, None)?;
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let id = ScriptId(NEXT.fetch_add(1, Ordering::Relaxed));
        let inner = Rc::new(Inner {
            engine: RefCell::new(engine),
            id,
            epoch: Cell::new(0),
            templates: RefCell::new(templates),
            slots: RefCell::default(),
            version: Cell::new(None),
            styles: RefCell::new(Styles::built(&self.bundle.styles)),
            bundle: RefCell::new(self.bundle),
            limits: self.limits,
            controls: self.controls,
            capabilities: self.capabilities,
            hear: self.hear,
            pending: RefCell::default(),
            waker: RefCell::new(None),
            calls: Cell::new(0),
        });
        SCRIPTS.with(|scripts| scripts.borrow_mut().insert(id, Rc::clone(&inner)));
        let driver = spawn_local(Driver(Rc::downgrade(&inner)));
        inner.apply(said);
        Ok(Script { id, driver })
    }
}

/// A script and its engine, on the thread that started it.
pub struct Script {
    id: ScriptId,
    driver: Task,
}

impl Script {
    pub fn builder(bundle: Bundle, controls: Controls) -> ScriptBuilder {
        ScriptBuilder {
            bundle,
            controls,
            limits: Limits::default(),
            capabilities: HashMap::new(),
            hear: None,
        }
    }

    /// The view of the component given to `createApp`. Mount it once.
    pub fn view(&self) -> AnyView {
        let id = self.id;
        let version = signal(0_u64);
        if let Some(inner) = id.get() {
            inner.version.set(Some(version));
        }
        dynamic(version, move |_| render::root(id))
            .grow()
            .into_any()
    }

    /// Continue with `bundle`, keeping state as [`Reloaded`] says. On an
    /// error the running script stays.
    pub fn reload(&self, bundle: Bundle) -> Result<Reloaded, ScriptError> {
        self.id
            .get()
            .map_or(Ok(Reloaded::Unchanged), |inner| inner.reload(bundle))
    }

    /// How often Rust called into JS so far.
    pub fn calls(&self) -> u64 {
        self.id.get().map_or(0, |inner| inner.calls.get())
    }

    pub(crate) fn id(&self) -> ScriptId {
        self.id
    }
}

impl Drop for Script {
    fn drop(&mut self) {
        self.driver.abort();
        let inner = SCRIPTS.with(|scripts| scripts.borrow_mut().remove(&self.id));
        drop(inner);
    }
}

thread_local! {
    static SCRIPTS: RefCell<HashMap<ScriptId, Rc<Inner>>> = RefCell::default();
}

/// Names a script from view closures, which must be `Send` although they
/// never leave the UI thread.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ScriptId(u32);

impl ScriptId {
    pub fn get(self) -> Option<Rc<Inner>> {
        SCRIPTS.with(|scripts| scripts.borrow().get(&self).cloned())
    }
}

pub(crate) struct Inner {
    id: ScriptId,
    engine: RefCell<Engine>,
    /// Counts engines: a view of an earlier one has nothing to tell this one.
    epoch: Cell<u32>,
    pub templates: RefCell<Templates>,
    pub slots: RefCell<HashMap<u32, Arc<[Signal<Value>]>>>,
    version: Cell<Option<Signal<u64>>>,
    bundle: RefCell<Bundle>,
    styles: RefCell<Styles>,
    limits: Limits,
    pub controls: Controls,
    capabilities: HashMap<String, Capability>,
    hear: Option<Hear>,
    pending: RefCell<Vec<Pin<Box<dyn Future<Output = Done>>>>>,
    waker: RefCell<Option<Waker>>,
    calls: Cell<u64>,
}

/// What a pending future tells JS.
enum Done {
    Call(Value, Result<Value, String>),
    Timer(Value),
}

/// Runs a script's timers and capability calls. They are the script's, not
/// the view's that started them: closing a view must not lose a store's
/// request.
struct Driver(Weak<Inner>);

impl Future for Driver {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let Some(inner) = self.0.upgrade() else {
            return Poll::Ready(());
        };
        *inner.waker.borrow_mut() = Some(cx.waker().clone());
        let mut done = Vec::new();
        inner.pending.borrow_mut().retain_mut(|future| {
            let Poll::Ready(result) = future.as_mut().poll(cx) else {
                return true;
            };
            done.push(result);
            false
        });
        for result in done {
            match result {
                Done::Timer(id) => inner.call(Entry::Timer, &[id]),
                Done::Call(id, Ok(value)) => inner.call(Entry::Settle, &[id, true.into(), value]),
                Done::Call(id, Err(error)) => {
                    inner.call(Entry::Settle, &[id, false.into(), error.into()])
                }
            };
        }
        Poll::Pending
    }
}

fn boot(
    bundle: &Bundle,
    limits: Limits,
    resume: Option<Value>,
) -> Result<(Engine, Templates, Vec<Value>), ScriptError> {
    let mut sources = Vec::with_capacity(3);
    if !bundle.vendor.is_empty() {
        sources.push(("vendor.js", &*bundle.vendor));
    }
    sources.push(("scripts.js", &*bundle.scripts));
    sources.push(("templates.js", &*bundle.templates));
    let engine = Engine::start(&sources, limits.memory, limits.call).map_err(ScriptError)?;
    let mut said = Vec::new();
    if let Some(state) = resume {
        let (result, more) = engine.call(Entry::Resume, &[state]);
        result.map_err(ScriptError)?;
        said.extend(more);
    }
    let (structure, more) = engine.call(Entry::Structure, &[]);
    said.extend(more);
    let templates = ir::templates(&structure.map_err(ScriptError)?);
    Ok((engine, templates, said))
}

impl Inner {
    pub fn epoch(&self) -> u32 {
        self.epoch.get()
    }

    /// The classes of a component's `<style>`.
    pub fn classes(&self, component: &str) -> &'static [(&'static str, Class)] {
        let edited = self.styles.borrow().classes(component);
        edited.unwrap_or_else(|| (self.controls.classes)(component))
    }

    /// A `style="…"`, if it is one that came with an edit.
    pub fn inline(&self, component: &str, text: &str) -> Option<Class> {
        self.styles.borrow().inline(component, text)
    }

    /// [`Controls::style`] for what an edit added to `:style`.
    pub fn restyle(&self, name: &str, value: &Value, css: Css, layout: &mut LayoutStyle) -> bool {
        self.styles.borrow_mut().restyle(name, value, css, layout)
    }

    /// Call JS and do what it asked for.
    pub fn call(&self, entry: Entry, args: &[Value]) -> Value {
        let (value, said) = self.ask(entry, args);
        self.apply(said);
        value
    }

    /// Call JS; the caller hands the second part to [`Self::apply`].
    pub fn ask(&self, entry: Entry, args: &[Value]) -> (Value, Vec<Value>) {
        self.calls.set(self.calls.get() + 1);
        let (result, said) = self.engine.borrow().call(entry, args);
        let value = result.unwrap_or_else(|error| {
            self.say(Level::Error, &error);
            Value::Null
        });
        (value, said)
    }

    pub fn say(&self, level: Level, message: &str) {
        match &self.hear {
            Some(hear) => hear(level, message),
            None if level == Level::Error => {
                report_error(message);
            }
            None => {}
        }
    }

    /// The outbox of `js/runtime.js`: entries of a kind and three parts.
    pub fn apply(&self, said: Vec<Value>) {
        for [kind, first, second, third] in said.as_chunks::<4>().0 {
            match kind.index() {
                Some(0) => {
                    let slot = first.index().zip(second.index()).and_then(|(scope, slot)| {
                        self.slots.borrow().get(&scope)?.get(slot as usize).copied()
                    });
                    if let Some(slot) = slot {
                        slot.try_update(|value| *value = third.clone());
                    }
                }
                Some(1) => self.start_call(first.clone(), second, third.clone()),
                Some(2) => {
                    let wait = Duration::from_secs_f64(
                        second.as_f64().unwrap_or(0.0).clamp(0.0, 1e12) / 1000.0,
                    );
                    let id = first.clone();
                    self.pend(async move {
                        sleep(wait).await;
                        Done::Timer(id)
                    });
                }
                Some(3) => {
                    let level = match first.as_str() {
                        Some("debug") => Level::Debug,
                        Some("warn") => Level::Warn,
                        Some("error") => Level::Error,
                        _ => Level::Info,
                    };
                    self.say(level, second.as_str().unwrap_or_default());
                }
                _ => {}
            }
        }
    }

    fn start_call(&self, id: Value, name: &Value, args: Value) {
        let name = name.as_str().unwrap_or_default();
        match self.capabilities.get(name) {
            Some(run) => {
                let answer = run(args);
                self.pend(async move { Done::Call(id, answer.await) });
            }
            None => {
                let error = format!("the host has no capability `{name}`");
                self.pend(async move { Done::Call(id, Err(error)) });
            }
        }
    }

    fn pend(&self, future: impl Future<Output = Done> + 'static) {
        self.pending.borrow_mut().push(Box::pin(future));
        if let Some(waker) = &*self.waker.borrow() {
            waker.wake_by_ref();
        }
    }

    pub fn reload(&self, bundle: Bundle) -> Result<Reloaded, ScriptError> {
        let (same_scripts, same_templates) = {
            let now = self.bundle.borrow();
            (
                now.vendor == bundle.vendor && now.scripts == bundle.scripts,
                now.templates == bundle.templates,
            )
        };
        // First, so that a stylesheet with an error changes nothing.
        let change = self.styles.borrow().change(self.id.0, &bundle.styles);
        let change: Change = change.map_err(ScriptError)?;
        for warning in &change.warnings {
            self.say(Level::Warn, warning);
        }
        let kept = match (same_scripts, same_templates) {
            (true, true) if change.rebuild => {
                self.detach();
                Reloaded::Styles
            }
            (true, true) if change.apply.is_empty() => Reloaded::Unchanged,
            (true, true) => Reloaded::Styles,
            (true, false) => {
                self.reload_templates(&bundle)?;
                Reloaded::Templates
            }
            (false, _) => {
                let state = self.call(Entry::Snapshot, &[]);
                let (engine, templates, said) = boot(&bundle, self.limits, Some(state))?;
                self.pending.borrow_mut().clear();
                self.slots.borrow_mut().clear();
                self.epoch.set(self.epoch.get() + 1);
                *self.templates.borrow_mut() = templates;
                let old = self.engine.replace(engine);
                drop(old);
                self.apply(said);
                Reloaded::Scripts
            }
        };
        let rebuild = change.rebuild || !(same_scripts && same_templates);
        *self.bundle.borrow_mut() = bundle;
        let shown = self.styles.borrow_mut().commit(change);
        shown.map_err(ScriptError)?;
        if rebuild && let Some(version) = self.version.get() {
            version.try_update(|version| *version += 1);
        }
        Ok(kept)
    }

    fn reload_templates(&self, bundle: &Bundle) -> Result<(), ScriptError> {
        let ran = self.engine.borrow().eval("templates.js", &bundle.templates);
        ran.map_err(ScriptError)?;
        let structure = self.call(Entry::Structure, &[]);
        self.detach();
        *self.templates.borrow_mut() = ir::templates(&structure);
        Ok(())
    }

    /// Close every view and keep the component instances for the next ones.
    fn detach(&self) {
        self.call(Entry::Detach, &[]);
        self.slots.borrow_mut().clear();
    }
}
