//! `fetch` and the other globals of a browser, and where errors come from.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use nana_ui::platform::{
    FetchCancellation, FetchError, FetchErrorKind, FetchHost, FetchPolicy, FetchRequest,
    FetchResponse, shared_fetch_host,
};
use nana_ui_script::{Bundle, Code, Level, Reloaded, Script, ScriptBuilder};

use super::{Stage, parts};

/// `tests/ui/web`, read as a window in development reads its bundle.
fn bundle() -> Bundle {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/dist/web");
    Bundle::read(dir).unwrap()
}

fn web(bundle: Bundle) -> ScriptBuilder {
    Script::builder(bundle, parts::CONTROLS)
}

/// Frames until `text` is said, for ten seconds at most.
fn wait(stage: &mut Stage, text: &str) -> String {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        stage.settle();
        let said = stage.said.borrow();
        if let Some((_, line)) = said.iter().find(|(_, line)| line.contains(text)) {
            return line.clone();
        }
        assert!(Instant::now() < end, "not said: {text}\n{said:#?}");
        drop(said);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Answers by path; what it cannot tell a script it counts.
#[derive(Debug, Default)]
struct Server {
    policy: FetchPolicy,
    running: AtomicUsize,
    cancelled: Arc<AtomicUsize>,
}

impl FetchHost for Server {
    fn fetch(&self, request: FetchRequest) -> Result<FetchResponse, FetchError> {
        self.fetch_cancellable(request, FetchCancellation::new())
    }

    fn fetch_cancellable(
        &self,
        request: FetchRequest,
        cancellation: FetchCancellation,
    ) -> Result<FetchResponse, FetchError> {
        self.policy.authorize_url(&request.url)?;
        let mut answer = FetchResponse {
            url: request.url.clone(),
            status: 200,
            status_text: "OK".into(),
            headers: Vec::new(),
            body: Vec::new(),
            redirected: false,
        };
        let path = request.url.strip_prefix("https://api.test").unwrap();
        match path.split(['?', '#']).next().unwrap() {
            "/echo" => {
                let headers: Vec<String> = request
                    .headers
                    .iter()
                    .map(|(name, value)| format!("[{name:?},{value:?}]"))
                    .collect();
                answer.headers = vec![("Content-Type".into(), "application/json".into())];
                answer.body = format!(
                    r#"{{"url":{:?},"method":{:?},"headers":[{}],"body":{:?}}}"#,
                    request.url,
                    request.method,
                    headers.join(","),
                    String::from_utf8(request.body).unwrap()
                )
                .into_bytes();
            }
            "/bytes" => answer.body = request.body,
            "/large" => answer.body = vec![255; 4 << 20],
            "/marked" => answer.body = b"\xef\xbb\xbfa".to_vec(),
            "/missing" => {
                answer.status = 404;
                answer.body = b"gone".to_vec();
            }
            "/empty" => answer.status = 204,
            "/count" => {
                let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
                std::thread::sleep(Duration::from_millis(5));
                self.running.fetch_sub(1, Ordering::SeqCst);
                answer.body = running.to_string().into_bytes();
            }
            "/slow" => {
                let end = Instant::now() + Duration::from_secs(5);
                while Instant::now() < end {
                    if let Err(error) = cancellation.check() {
                        self.cancelled.fetch_add(1, Ordering::SeqCst);
                        return Err(error);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            _ => {
                let refused = "connection refused";
                return Err(FetchError::new(FetchErrorKind::Network, refused));
            }
        }
        Ok(answer)
    }

    fn policy(&self) -> &FetchPolicy {
        &self.policy
    }
}

#[test]
fn globals_of_a_browser_answer_as_there() {
    let mut policy = FetchPolicy::default();
    policy.allow_origin("https://api.test").unwrap();
    policy.worker_count = 2;
    let cancelled = Arc::new(AtomicUsize::new(0));
    let server = Server {
        policy,
        cancelled: Arc::clone(&cancelled),
        ..Server::default()
    };
    let mut stage = Stage::new(web(bundle()).fetch(shared_fetch_host(server)));
    stage.click("check");
    wait(&mut stage, "checked");
    assert_eq!(stage.errors(), Vec::<String>::new());
    // The aborted one and the one out of time ended in Rust too.
    let end = Instant::now() + Duration::from_secs(5);
    while cancelled.load(Ordering::SeqCst) < 2 {
        assert!(Instant::now() < end, "a request still runs");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn nothing_is_fetched_that_the_host_did_not_allow() {
    let mut stage = Stage::new(web(bundle()));
    stage.click("ask");
    wait(
        &mut stage,
        "TypeError: fetch: the host gave this script no `FetchHost`",
    );

    let mut stage = Stage::new(web(bundle()).fetch(shared_fetch_host(Server::default())));
    stage.click("ask");
    wait(
        &mut stage,
        "TypeError: fetch origin `https://api.test` is not authorized by the host",
    );
}

/// `line:column` of `part` in a file of `tests/ui/web`.
fn place(file: &str, part: &str) -> String {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/ui/web");
    let text = std::fs::read_to_string(format!("{dir}/{file}")).unwrap();
    let at = text.find(part).unwrap();
    let line = text[..at].matches('\n').count() + 1;
    let start = text[..at].rfind('\n').map_or(0, |at| at + 1);
    format!(
        "{file}:{line}:{}",
        text[start..at].encode_utf16().count() + 1
    )
}

#[test]
fn errors_name_the_line_they_come_from() {
    let mut stage = Stage::new(web(bundle()));
    for (click, wanted) in [
        ("handler", place("faults.ts", "what);")),
        ("timer", place("faults.ts", "what);")),
        ("promise", place("faults.ts", "what);")),
        ("setup", place("Broken.vue", "deep.gone")),
        ("template", place("Web.vue", "user.name!")),
    ] {
        stage.said.borrow_mut().clear();
        stage.click(click);
        let error = wait(&mut stage, &wanted);
        assert!(!error.contains("scripts.js"), "{click}: {error}");
        let level = stage.said.borrow()[0].0;
        assert!(level == Level::Error || level == Level::Warn);
    }
    // Who called it, too.
    stage.said.borrow_mut().clear();
    stage.click("handler");
    wait(&mut stage, &place("Web.vue", "thrown('handler')"));
}

#[test]
fn a_reload_brings_its_own_map() {
    let mut stage = Stage::new(web(bundle()));
    // The first one also takes the styles over from the build.
    stage.script.reload(bundle()).unwrap();
    let mut next = bundle();
    next.scripts_map = next.scripts_map.replace("faults.ts", "moved.ts").into();
    // Only the lines moved, as when a template above the script grows.
    assert_eq!(stage.script.reload(next).unwrap(), Reloaded::Unchanged);
    stage.settle();
    stage.click("handler");
    wait(&mut stage, "moved.ts:3:");

    stage.said.borrow_mut().clear();
    let mut next = bundle();
    let Code::Text(text) = next.scripts else {
        panic!("compiled")
    };
    next.scripts = format!("{text}\n").into();
    next.scripts_map = next.scripts_map.replace("faults.ts", "again.ts").into();
    assert_eq!(stage.script.reload(next).unwrap(), Reloaded::Scripts);
    stage.settle();
    stage.click("handler");
    wait(&mut stage, "again.ts:3:");
}

#[test]
fn a_release_has_no_map_and_says_where_in_the_bundle() {
    let mut stage = Stage::new(web(Bundle {
        scripts_map: "".into(),
        ..bundle()
    }));
    stage.click("handler");
    wait(&mut stage, "(scripts.js:");
}
