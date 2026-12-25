//! The JS engine. Nothing outside this file names it: replacing it means
//! rewriting this file.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rquickjs::context::EvalOptions;
use rquickjs::{Array, CatchResultExt, Context, Ctx, Function, Object, Persistent, Runtime};

use crate::value::Value;

pub(crate) struct Engine {
    // Fields drop in order, and a kept function must go before its runtime.
    functions: [Persistent<Function<'static>>; Entry::ALL.len()],
    context: Context,
    _runtime: Runtime,
    clock: Arc<Deadline>,
    budget: Duration,
}

/// The functions of `__nana` in `js/runtime.js`.
#[derive(Clone, Copy)]
pub(crate) enum Entry {
    Take,
    Open,
    Mounted,
    Close,
    Event,
    Settle,
    Timer,
    Detach,
    Resume,
    Snapshot,
    Structure,
}

impl Entry {
    const ALL: [(Self, &'static str); 11] = [
        (Self::Take, "take"),
        (Self::Open, "open"),
        (Self::Mounted, "mounted"),
        (Self::Close, "close"),
        (Self::Event, "event"),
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
            let taken = match self.invoke(&ctx, Entry::Take, &[]) {
                Ok(Value::List(items)) => items.to_vec(),
                _ => Vec::new(),
            };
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
        run().catch(ctx).map_err(|error| error.to_string())
    }
}

fn eval(ctx: &Ctx<'_>, name: &str, code: &str) -> Result<(), String> {
    let mut options = EvalOptions::default();
    options.strict = false;
    options.filename = Some(name.to_owned());
    ctx.eval_with_options::<(), _>(code, options)
        .catch(ctx)
        .map_err(|error| error.to_string())
}

fn to_js<'js>(ctx: &Ctx<'js>, value: &Value) -> rquickjs::Result<rquickjs::Value<'js>> {
    Ok(match value {
        Value::Null => rquickjs::Value::new_null(ctx.clone()),
        Value::Bool(value) => rquickjs::Value::new_bool(ctx.clone(), *value),
        Value::Number(value) => rquickjs::Value::new_number(ctx.clone(), *value),
        Value::Text(text) => rquickjs::String::from_str(ctx.clone(), text)?.into_value(),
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
