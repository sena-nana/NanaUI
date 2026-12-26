//! One page twice: `ui/` with TypeScript scripts and `twin/` with Rust ones.

use std::cell::Cell;

use nana_ui_script::{Bundle, Script, ScriptBuilder, ScriptError, Value};

/// The bindings and the bundle of `ui/`.
pub mod ui {
    include!(concat!(env!("OUT_DIR"), "/nana_script.rs"));
}

pub mod widgets;

/// The page of `twin/`.
pub mod twin {
    use crate::model::{Todo, Todos};

    include!(concat!(env!("OUT_DIR"), "/nana_views.rs"));
}

thread_local! {
    /// How many todos `todos.load` answers with.
    pub static STORED: Cell<u32> = const { Cell::new(1000) };
}

pub fn stored_title(id: u32) -> String {
    format!("第 {id} 件事")
}

/// The script of `ui/` with what it may ask the host for.
pub fn builder() -> ScriptBuilder {
    with(ui::BUNDLE)
}

/// The same with another build of it.
pub fn with(bundle: Bundle) -> ScriptBuilder {
    Script::builder(bundle, ui::CONTROLS).capability("todos.load", |args| async move {
        if args.get("userId").as_str().is_none() {
            return Err("todos.load needs a userId".into());
        }
        Ok(Value::list((1..=STORED.get()).map(|id| {
            Value::object([
                ("id", id.into()),
                ("title", stored_title(id).into()),
                ("done", (id % 3 == 0).into()),
            ])
        })))
    })
}

pub fn start() -> Result<Script, ScriptError> {
    builder().start()
}

/// What `ui/stores/todos.ts` is, for the Rust page.
pub mod model {
    use std::sync::Arc;

    use nana_ui::runtime::view::{Computed, Signal, computed, signal, spawn_local};

    use crate::{STORED, stored_title};

    #[derive(Clone, PartialEq)]
    pub struct Todo {
        pub id: u32,
        pub title: Arc<str>,
        pub done: Signal<bool>,
    }

    #[derive(Clone, Copy)]
    pub struct Todos {
        pub list: Signal<Vec<Todo>>,
        pub query: Signal<String>,
        pub shown: Computed<Vec<Todo>>,
        pub left: Computed<usize>,
    }

    impl Todos {
        #[expect(clippy::new_without_default, reason = "signals need a scope")]
        pub fn new() -> Self {
            let list = signal(Vec::<Todo>::new());
            let query = signal(String::new());
            let shown = computed(move || {
                let query = query.get();
                let list = list.get();
                list.into_iter()
                    .filter(|todo| todo.title.contains(&query))
                    .collect()
            });
            let left = computed(move || {
                list.with(|list: &Vec<Todo>| list.iter().filter(|todo| !todo.done.get()).count())
            });
            Self {
                list,
                query,
                shown,
                left,
            }
        }

        pub fn load(self) {
            spawn_local(async move {
                let todo = |id| Todo {
                    id,
                    title: stored_title(id).into(),
                    done: signal(id % 3 == 0),
                };
                self.list.set((1..=STORED.get()).map(todo).collect());
            });
        }

        pub fn add(self, title: &str) {
            let title = title.trim();
            self.list.update(|list| {
                let id = list.iter().map(|todo| todo.id).max().unwrap_or(0) + 1;
                let todo = Todo {
                    id,
                    title: title.into(),
                    done: signal(false),
                };
                list.insert(0, todo);
            });
        }

        pub fn remove(self, id: u32) {
            self.list.update(|list| list.retain(|todo| todo.id != id));
        }
    }
}

/// Runs a window with one of the pages in it.
pub mod window {
    use std::collections::HashMap;

    use nana_ui::runtime::{AppContext, DocumentId, FrameworkError};
    use nana_ui::{
        ApplicationIdentity, ApplicationState, ApplicationWindow, DiagnosticsConfig,
        HostedRunError, NanaApplication, RuntimeApplication, RuntimeProgramContext,
        RuntimeProgramUpdate, WindowDescriptor,
    };

    /// A page and whatever must live as long as it.
    pub trait Page: 'static {
        const NAME: &'static str;

        fn open(cx: &mut AppContext, document: DocumentId) -> Result<Self, FrameworkError>
        where
            Self: Sized;
    }

    struct App<P>(Option<P>);

    impl<P: Page> ApplicationState for App<P> {
        type Message = ();
        type Error = FrameworkError;

        fn initialize(_: &RuntimeProgramContext<()>) -> Result<Self, FrameworkError> {
            Ok(Self(None))
        }

        fn build(
            &mut self,
            window: &mut ApplicationWindow,
            _: &RuntimeProgramContext<()>,
        ) -> Result<(), FrameworkError> {
            let document = window.document.document();
            let cx = window.document.context_mut();
            nana_ui::runtime::register_builtins(cx);
            self.0 = Some(P::open(cx, document)?);
            Ok(())
        }

        fn update(
            &mut self,
            (): (),
            _: &mut HashMap<nana_ui::platform::WindowId, ApplicationWindow>,
            _: &RuntimeProgramContext<()>,
        ) -> RuntimeProgramUpdate {
            RuntimeProgramUpdate::default()
        }
    }

    pub fn run<P: Page>() -> Result<(), HostedRunError> {
        let id = format!("dev.nanaui.{}", P::NAME);
        let identity = ApplicationIdentity::new(id, P::NAME, env!("CARGO_PKG_VERSION"));
        NanaApplication::builder(identity)
            .diagnostics(DiagnosticsConfig::default())
            .run::<RuntimeApplication<App<P>>>(
                WindowDescriptor::new(P::NAME).initial_size(480.0, 640.0),
            )
    }
}
