//! `fetch`: what `js/web/fetch.js` asks for, over the host's [`FetchHost`].

use std::cell::{Cell, RefCell};
use std::future::poll_fn;
use std::rc::Rc;
use std::task::{Poll, Waker};

use nana_ui_platform::{FetchCancellation, FetchRequest, FetchResponse, SharedFetchHost};
use nana_ui_runtime::view::spawn_blocking;

use crate::script::Answer;
use nana_ui_script_engine::Value;

pub(crate) type Fetch = Box<dyn Fn(Value) -> Answer>;

/// Behind a function that only `ScriptBuilder::fetch` names, so that nothing
/// here is linked without it.
pub(crate) fn over(host: SharedFetchHost) -> Fetch {
    let gate = Rc::new(Gate {
        free: Cell::new(host.policy().worker_count.max(1)),
        waiting: RefCell::default(),
    });
    Box::new(move |request| {
        let host = SharedFetchHost::clone(&host);
        let gate = Rc::clone(&gate);
        Box::pin(async move {
            let request = read(&request);
            let _turn = Turn::take(gate).await;
            let running = Running(FetchCancellation::new());
            let cancellation = running.0.clone();
            let answer =
                spawn_blocking(move || host.fetch_cancellable(request, cancellation).map(write));
            answer.await.map_err(|error| error.message)
        })
    })
}

/// Ends the transfer when nobody waits for it any more.
struct Running(FetchCancellation);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

/// How many requests may run, each on a thread of its own.
struct Gate {
    free: Cell<usize>,
    waiting: RefCell<Vec<Waker>>,
}

struct Turn(Rc<Gate>);

impl Turn {
    async fn take(gate: Rc<Gate>) -> Self {
        poll_fn(|cx| match gate.free.get().checked_sub(1) {
            Some(left) => {
                gate.free.set(left);
                Poll::Ready(())
            }
            None => {
                gate.waiting.borrow_mut().push(cx.waker().clone());
                Poll::Pending
            }
        })
        .await;
        Self(gate)
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.free.set(self.0.free.get() + 1);
        for waker in self.0.waiting.take() {
            waker.wake();
        }
    }
}

fn read(request: &Value) -> FetchRequest {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let headers = request.get("headers").items().as_chunks::<2>().0;
    FetchRequest {
        url: text(request.get("url")),
        method: text(request.get("method")),
        headers: headers
            .iter()
            .map(|[name, value]| (text(name), text(value)))
            .collect(),
        body: match request.get("body") {
            Value::Bytes(bytes) => bytes.to_vec(),
            body => text(body).into_bytes(),
        },
    }
}

/// The head and the body, which is text when it is UTF-8: that is what most
/// is asked for as, and it is checked here, off the UI thread.
fn write(response: FetchResponse) -> Value {
    let headers = response.headers.into_iter();
    let head = Value::object([
        ("url", response.url.into()),
        ("status", response.status.into()),
        ("statusText", response.status_text.into()),
        ("redirected", response.redirected.into()),
        (
            "headers",
            Value::list(headers.map(|(name, value)| [name, value].into())),
        ),
    ]);
    // `text()` drops a byte order mark and `arrayBuffer()` does not.
    let marked = response.body.starts_with(b"\xef\xbb\xbf");
    let body = match String::from_utf8(response.body) {
        Ok(text) if !marked => text.into(),
        Ok(text) => Value::Bytes(text.into_bytes().into()),
        Err(error) => Value::Bytes(error.into_bytes().into()),
    };
    [head, body].into()
}
