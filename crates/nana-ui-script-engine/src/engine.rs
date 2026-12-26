//! The JS engine. Nothing outside this file names it: replacing it means
//! rewriting this file.

use std::borrow::Cow;
use std::cell::RefCell;
use std::ffi::CString;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rquickjs::context::EvalOptions;
use rquickjs::{
    Array, CaughtError, Context, Ctx, Function, Object, Persistent, Runtime, TypedArray, qjs,
};

use crate::protocol;
use crate::value::Value;

/// A script for [`Engine::start`].
#[derive(Clone, PartialEq, Eq)]
pub enum Code {
    Text(Cow<'static, str>),
    /// What [`compile`] made of a text, which starts several times as fast.
    /// The engine trusts it: anything else, or that of another version of
    /// this crate, can do whatever native code can.
    Compiled(&'static [u8]),
}

impl Code {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Text(text) => text.is_empty(),
            Self::Compiled(code) => code.is_empty(),
        }
    }
}

impl Default for Code {
    fn default() -> Self {
        Self::Text(Cow::Borrowed(""))
    }
}

impl From<String> for Code {
    fn from(text: String) -> Self {
        Self::Text(text.into())
    }
}

impl From<&'static str> for Code {
    fn from(text: &'static str) -> Self {
        Self::Text(text.into())
    }
}

pub struct Engine {
    // Fields drop in order, and a kept function must go before its runtime.
    functions: [Persistent<Function<'static>>; Entry::ALL.len()],
    context: Context,
    _runtime: Runtime,
    clock: Arc<Deadline>,
    budget: Duration,
    rejected: Rejected,
}

/// Promises that failed with nobody listening yet, and what with.
type Rejected = Rc<RefCell<Vec<(qjs::JSValue, String)>>>;

/// The functions of `__nana` in `js/runtime.js`.
#[derive(Clone, Copy)]
pub enum Entry {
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

/// The heap that is there before the engine first looks for garbage. By itself
/// it would do so many times while a page starts, when next to nothing is.
const FIRST_COLLECTION: usize = 8 << 20;

/// Stack one call into JS may use.
const STACK: usize = 512 << 10;

/// Count [`STACK`] from here. The engine counts from where it was created,
/// so the Rust frames of a deeply nested page would use up what JS has;
/// rquickjs corrects that only with its `parallel` feature.
fn from_here(ctx: &Ctx<'_>) {
    // SAFETY: the context is alive and locked by this thread, on whose stack
    // the engine runs next.
    unsafe {
        let runtime = qjs::JS_GetRuntime(ctx.as_raw().as_ptr());
        qjs::JS_UpdateStackTop(runtime);
    }
}

impl Engine {
    /// A fresh engine with `sources` (name, code) run in it.
    pub fn start(
        sources: &[(&str, &Code)],
        memory: usize,
        budget: Duration,
    ) -> Result<Self, String> {
        let error = |error: rquickjs::Error| error.to_string();
        let runtime = Runtime::new().map_err(error)?;
        runtime.set_memory_limit(memory);
        runtime.set_gc_threshold(FIRST_COLLECTION.min(memory / 32));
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

    pub fn eval(&self, name: &str, code: &Code) -> Result<(), String> {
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
                taken.extend([
                    protocol::LOG.into(),
                    "error".into(),
                    text.into(),
                    Value::Null,
                ]);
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
        run().map_err(|error| caught(error, ctx))
    }
}

/// `text` as JSON, in an engine of its own. For what is read once.
pub fn json(text: &str) -> Option<Value> {
    let runtime = Runtime::new().ok()?;
    let context = Context::custom::<rquickjs::context::intrinsic::Json>(&runtime).ok()?;
    context.with(|ctx| from_js(&ctx.json_parse(text).ok()?, 0).ok())
}

fn same(one: qjs::JSValue, other: qjs::JSValue) -> bool {
    // SAFETY: both are objects, whose pointer is read and not followed.
    unsafe { qjs::JS_VALUE_GET_PTR(one) == qjs::JS_VALUE_GET_PTR(other) }
}

fn caught<'js>(error: rquickjs::Error, ctx: &Ctx<'js>) -> String {
    match CaughtError::from_error(ctx, error) {
        CaughtError::Error(error) => error.to_string(),
        CaughtError::Exception(error) => describe(error.as_value()),
        CaughtError::Value(value) => describe(&value),
    }
}

/// What was thrown, as `show` in `js/outbox.js` prints it.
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

/// `text` as [`Code::Compiled`]. It keeps the places of errors and leaves out
/// the text itself, so `toString` of a function does not show it.
pub fn compile(name: &str, text: &str) -> Result<Vec<u8>, String> {
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    let context = Context::full(&runtime).map_err(|e| e.to_string())?;
    let text = CString::new(text).map_err(|e| format!("{name}: {e}"))?;
    let file = CString::new(name).map_err(|e| e.to_string())?;
    context.with(|ctx| {
        let flags = qjs::JS_EVAL_TYPE_GLOBAL | qjs::JS_EVAL_FLAG_COMPILE_ONLY;
        let raw = ctx.as_raw().as_ptr();
        // SAFETY: the context is alive and locked, `text` ends with a zero
        // that its length leaves out, and `function` frees what it is given.
        let function = unsafe {
            let length = text.as_bytes().len();
            let made = qjs::JS_Eval(raw, text.as_ptr(), length as _, file.as_ptr(), flags as _);
            owned(&ctx, made)?
        };
        let flags = qjs::JS_WRITE_OBJ_BYTECODE | qjs::JS_WRITE_OBJ_STRIP_SOURCE;
        let mut length = 0;
        // SAFETY: as above; what comes back is `length` bytes, or null, and
        // is ours to free.
        unsafe {
            let bytes = qjs::JS_WriteObject(raw, &mut length, function.as_raw(), flags as _);
            if bytes.is_null() {
                return Err(caught(rquickjs::Error::Exception, &ctx));
            }
            let code = std::slice::from_raw_parts(bytes, length as usize).to_vec();
            qjs::js_free(raw, bytes.cast());
            Ok(code)
        }
    })
}

/// A value the engine returned, or the exception that says there is none.
///
/// # Safety
/// `value` is of `ctx`, and the caller's to free.
unsafe fn owned<'js>(ctx: &Ctx<'js>, value: qjs::JSValue) -> Result<rquickjs::Value<'js>, String> {
    // SAFETY: an exception is a mark and holds nothing; for the rest see above.
    unsafe {
        if qjs::JS_IsException(value) {
            return Err(caught(rquickjs::Error::Exception, ctx));
        }
        Ok(rquickjs::Value::from_raw(ctx.clone(), value))
    }
}

fn eval(ctx: &Ctx<'_>, name: &str, code: &Code) -> Result<(), String> {
    let text = match code {
        Code::Text(text) => &**text,
        Code::Compiled(code) => {
            let raw = ctx.as_raw().as_ptr();
            // SAFETY: the context is alive and locked, and `Code::Compiled`
            // is what `compile` made. Running it frees the function.
            return unsafe {
                let flags = qjs::JS_READ_OBJ_BYTECODE as _;
                let read = qjs::JS_ReadObject(raw, code.as_ptr(), code.len() as _, flags);
                if qjs::JS_IsException(read) {
                    return Err(caught(rquickjs::Error::Exception, ctx));
                }
                owned(ctx, qjs::JS_EvalFunction(raw, read)).map(drop)
            };
        }
    };
    let mut options = EvalOptions::default();
    options.strict = false;
    options.filename = Some(name.to_owned());
    ctx.eval_with_options::<(), _>(text, options)
        .map_err(|error| caught(error, ctx))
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

#[cfg(test)]
mod tests {
    use super::*;

    const ENTRIES: &str = "globalThis.__nana = Object.fromEntries(
        ['take', 'open', 'mounted', 'close', 'event', 'ticked', 'settle', 'timer', 'detach',
         'resume', 'snapshot', 'structure'].map((name) => [name, () => name]));
        __nana.open = (text) => { throw new Error(`中${text}`) };";

    fn engine(code: &Code) -> Result<Engine, String> {
        Engine::start(&[("a.js", code)], 64 << 20, Duration::from_secs(2))
    }

    fn compiled(text: &str) -> Code {
        Code::Compiled(compile("a.js", text).unwrap().leak())
    }

    #[test]
    fn compiled_code_runs_and_fails_as_its_text_does() {
        let [text, code] =
            [Code::from(ENTRIES), compiled(ENTRIES)].map(|code| engine(&code).unwrap());
        for (entry, args) in [(Entry::Close, vec![]), (Entry::Open, vec!["文".into()])] {
            let (one, other) = (text.call(entry, &args).0, code.call(entry, &args).0);
            assert_eq!(one, other);
        }
        let error = code.call(Entry::Open, &["文".into()]).0.unwrap_err();
        assert!(
            error.contains("中文") && error.contains("a.js:4:"),
            "{error}"
        );

        let [text, code] = ["x.y", "\n\n  null.y"]
            .map(|text| [text.into(), compiled(text)].map(|code| engine(&code).err().unwrap()));
        assert_eq!(text[0], text[1]);
        assert_eq!(code[0], code[1]);
        assert!(code[1].contains("a.js:3:"), "{}", code[1]);
    }

    #[test]
    fn what_does_not_parse_is_said_when_it_is_compiled() {
        let error = compile("a.js", "let a;\nlet a = {").unwrap_err();
        assert!(
            error.contains("SyntaxError") && error.contains("a.js:2"),
            "{error}"
        );
        assert!(engine(&Code::Compiled(b"\x01nothing of ours")).is_err());
    }
}
