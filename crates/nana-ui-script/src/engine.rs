//! The JS engine. Nothing outside this file names it: replacing it means
//! rewriting this file.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rquickjs::context::EvalOptions;
use rquickjs::{
    Array, CatchResultExt, CaughtError, Context, Ctx, Function, Object, Persistent, Runtime,
    TypedArray,
};

use crate::value::Value;

pub(crate) struct Engine {
    // Fields drop in order, and a kept function must go before its runtime.
    functions: [Persistent<Function<'static>>; Entry::ALL.len()],
    context: Context,
    _runtime: Runtime,
    clock: Arc<Deadline>,
    budget: Duration,
    rejected: Rejected,
}

/// Promises that failed with nobody listening yet, and what with.
type Rejected = Rc<RefCell<Vec<(rquickjs::qjs::JSValue, String)>>>;

/// A console line in the outbox, as in `js/runtime.js`.
const LOG: u32 = 3;

/// The functions of `__nana` in `js/runtime.js`.
#[derive(Clone, Copy)]
pub(crate) enum Entry {
    Take,
    Open,
    Mounted,
    Close,
    Event,
    Ticked,
    Settle,
    Timer,
    Detach,
    Resume,
    Snapshot,
    Structure,
}

impl Entry {
    const ALL: [(Self, &'static str); 12] = [
        (Self::Take, "take"),
        (Self::Open, "open"),
        (Self::Mounted, "mounted"),
        (Self::Close, "close"),
        (Self::Event, "event"),
        (Self::Ticked, "ticked"),
        (Self::Settle, "settle"),
        (Self::Timer, "timer"),
        (Self::Detach, "detach"),
        (Self::Resume, "resume"),
        (Self::Snapshot, "snapshot"),
        (Self::Structure, "structure"),
    ];
}

/// When the running call must end, in milliseconds since `start`.
struct Deadline {
    start: Instant,
    at: AtomicU64,
}

impl Deadline {
    fn set(&self, budget: Duration) {
        let at = (self.start.elapsed() + budget).as_millis() as u64;
        self.at.store(at, Ordering::Relaxed);
    }

    fn passed(&self) -> bool {
        self.start.elapsed().as_millis() as u64 > self.at.load(Ordering::Relaxed)
    }
}

/// Stack one call into JS may use.
const STACK: usize = 512 << 10;

/// Count [`STACK`] from here. The engine counts from where it was created,
/// so the Rust frames of a deeply nested page would use up what JS has;
/// rquickjs corrects that only with its `parallel` feature.
fn from_here(ctx: &Ctx<'_>) {
    // SAFETY: the context is alive and locked by this thread, on whose stack
    // the engine runs next.
    unsafe {
        let runtime = rquickjs::qjs::JS_GetRuntime(ctx.as_raw().as_ptr());
        rquickjs::qjs::JS_UpdateStackTop(runtime);
    }
}

impl Engine {
    /// A fresh engine with `sources` (name, code) run in it.
    pub fn start(
        sources: &[(&str, &str)],
        memory: usize,
        budget: Duration,
    ) -> Result<Self, String> {
        let error = |error: rquickjs::Error| error.to_string();
        let runtime = Runtime::new().map_err(error)?;
        runtime.set_memory_limit(memory);
        runtime.set_max_stack_size(STACK);
        let clock = Arc::new(Deadline {
            start: Instant::now(),
            at: AtomicU64::new(0),
        });
        let watch = Arc::clone(&clock);
        runtime.set_interrupt_handler(Some(Box::new(move || watch.passed())));
        let rejected = Rejected::default();
        let seen = Rc::clone(&rejected);
        runtime.set_host_promise_rejection_tracker(Some(Box::new(
            move |_, promise, reason, handled| {
                // Only compared: the promise may be gone.
                let promise = promise.as_raw();
                let mut seen = seen.borrow_mut();
                if !handled {
                    seen.push((promise, describe(&reason)));
                } else if let Some(at) = seen.iter().rposition(|(one, _)| same(*one, promise)) {
                    seen.remove(at);
                }
            },
        )));
        let context = Context::full(&runtime).map_err(error)?;
        clock.set(budget.max(Duration::from_secs(10)));
        let functions = context.with(|ctx| {
            for (name, code) in sources {
                eval(&ctx, name, code)?;
            }
            ctx.drain_jobs().map_err(|e| e.to_string())?;
            let nana: Object = ctx.globals().get("__nana").map_err(error)?;
            let mut functions = Vec::with_capacity(Entry::ALL.len());
            for (_, name) in Entry::ALL {
                let function: Function = nana.get(name).map_err(error)?;
                // Methods keep `this`.
                let bind: Function = function.get("bind").map_err(error)?;
                let bound: Function = bind
                    .call((rquickjs::function::This(function), nana.clone()))
                    .map_err(error)?;
                functions.push(Persistent::save(&ctx, bound));
            }
            functions
                .try_into()
                .map_err(|_| String::from("missing entry"))
        })?;
        Ok(Self {
            functions,
            context,
            _runtime: runtime,
            clock,
            budget,
            rejected,
        })
    }

    pub fn eval(&self, name: &str, code: &str) -> Result<(), String> {
        self.clock.set(self.budget);
        self.context.with(|ctx| {
            from_here(&ctx);
            eval(&ctx, name, code)
        })
    }

    /// Call `entry`, run the microtasks it queued, and return its value with
    /// what JS left in its outbox.
    pub fn call(&self, entry: Entry, args: &[Value]) -> (Result<Value, String>, Vec<Value>) {
        self.clock.set(self.budget);
        self.context.with(|ctx| {
            from_here(&ctx);
            let result = self.invoke(&ctx, entry, args);
            let jobs = ctx.drain_jobs().map_err(|e| e.to_string());
            // What was said before a call ran out of time still arrives.
            self.clock.set(self.budget);
            let mut taken = match self.invoke(&ctx, Entry::Take, &[]) {
                Ok(Value::List(items)) => items.to_vec(),
                _ => Vec::new(),
            };
            for (_, reason) in self.rejected.take() {
                let text = format!("Uncaught (in promise) {reason}");
                taken.extend([LOG.into(), "error".into(), text.into(), Value::Null]);
            }
            (result.and_then(|value| jobs.map(|()| value)), taken)
        })
    }

    fn invoke(&self, ctx: &Ctx<'_>, entry: Entry, args: &[Value]) -> Result<Value, String> {
        let run = || -> rquickjs::Result<Value> {
            let function = self.functions[entry as usize].clone().restore(ctx)?;
            let mut list = rquickjs::function::Args::new(ctx.clone(), args.len());
            for arg in args {
                list.push_arg(to_js(ctx, arg)?)?;
            }
            from_js(&function.call_arg::<rquickjs::Value>(list)?, 0)
        };
        run().catch(ctx).map_err(caught)
    }
}

/// `text` as JSON, in an engine of its own. For what is read once.
pub(crate) fn json(text: &str) -> Option<Value> {
    let runtime = Runtime::new().ok()?;
    let context = Context::custom::<rquickjs::context::intrinsic::Json>(&runtime).ok()?;
    context.with(|ctx| from_js(&ctx.json_parse(text).ok()?, 0).ok())
}

fn same(one: rquickjs::qjs::JSValue, other: rquickjs::qjs::JSValue) -> bool {
    // SAFETY: both are objects, whose pointer is read and not followed.
    unsafe { rquickjs::qjs::JS_VALUE_GET_PTR(one) == rquickjs::qjs::JS_VALUE_GET_PTR(other) }
}

fn caught(error: CaughtError<'_>) -> String {
    match error {
        CaughtError::Error(error) => error.to_string(),
        CaughtError::Exception(error) => describe(error.as_value()),
        CaughtError::Value(value) => describe(&value),
    }
}

/// What was thrown, as `show` in `js/runtime.js` prints it.
fn describe(value: &rquickjs::Value<'_>) -> String {
    let field = |name: &str| value.as_object()?.get::<_, Option<String>>(name).ok()?;
    match field("message") {
        Some(message) => format!(
            "{}: {message}\n{}",
            field("name").unwrap_or_default(),
            field("stack").unwrap_or_default()
        ),
        None => match from_js(value, 0) {
            Ok(Value::Text(text)) => text.to_string(),
            other => format!("{:?}", other.unwrap_or_default()),
        },
    }
}

fn eval(ctx: &Ctx<'_>, name: &str, code: &str) -> Result<(), String> {
    let mut options = EvalOptions::default();
    options.strict = false;
    options.filename = Some(name.to_owned());
    ctx.eval_with_options::<(), _>(code, options)
        .catch(ctx)
        .map_err(caught)
}

fn to_js<'js>(ctx: &Ctx<'js>, value: &Value) -> rquickjs::Result<rquickjs::Value<'js>> {
    Ok(match value {
        Value::Null => rquickjs::Value::new_null(ctx.clone()),
        Value::Bool(value) => rquickjs::Value::new_bool(ctx.clone(), *value),
        Value::Number(value) => rquickjs::Value::new_number(ctx.clone(), *value),
        Value::Text(text) => rquickjs::String::from_str(ctx.clone(), text)?.into_value(),
        Value::Bytes(bytes) => TypedArray::new_copy(ctx.clone(), bytes)?.into_value(),
        Value::List(items) => {
            let list = Array::new(ctx.clone())?;
            for (at, item) in items.iter().enumerate() {
                list.set(at, to_js(ctx, item)?)?;
            }
            list.into_value()
        }
        Value::Object(fields) => {
            let object = Object::new(ctx.clone())?;
            for (key, value) in fields.iter() {
                object.set(&**key, to_js(ctx, value)?)?;
            }
            object.into_value()
        }
    })
}

/// Deeper than any template nests; JS objects can refer to themselves.
const MAX_DEPTH: usize = 128;

fn from_js(value: &rquickjs::Value<'_>, depth: usize) -> rquickjs::Result<Value> {
    if depth > MAX_DEPTH {
        return Ok(Value::Null);
    }
    if let Some(value) = value.as_bool() {
        return Ok(Value::Bool(value));
    }
    if let Some(value) = value.as_number() {
        return Ok(Value::Number(value));
    }
    if let Some(text) = value.as_string() {
        return Ok(Value::Text(text.to_string()?.into()));
    }
    if let Some(list) = value.as_array() {
        let items: rquickjs::Result<Vec<Value>> = list
            .iter::<rquickjs::Value>()
            .map(|item| from_js(&item?, depth + 1))
            .collect();
        return Ok(Value::List(items?.into()));
    }
    if value.is_function() {
        return Ok(Value::Null);
    }
    if let Some(object) = value.as_object() {
        if let Some(bytes) = object.as_typed_array::<u8>() {
            // SAFETY: no JS runs while the slice is read.
            return Ok(Value::Bytes(
                unsafe { bytes.as_bytes() }.unwrap_or_default().into(),
            ));
        }
        let fields: rquickjs::Result<Vec<(Arc<str>, Value)>> = object
            .props::<String, rquickjs::Value>()
            .map(|field| {
                let (key, value) = field?;
                Ok((key.into(), from_js(&value, depth + 1)?))
            })
            .collect();
        return Ok(Value::Object(fields?.into()));
    }
    Ok(Value::Null)
}
