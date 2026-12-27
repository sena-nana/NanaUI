//! The same page with TypeScript and with Rust scripts, headless: time from
//! an input to a laid-out frame, 1,000 todos in the list.
//!
//! `cargo run --profile dist -p ts-script --bin ts-script-benchmark`

use std::cell::RefCell;
use std::time::{Duration, Instant};

use nana_ui::NanaTextShaper;
use nana_ui::runtime::view::{AnyView, IntoView};
use nana_ui::runtime::{
    Checkbox, ComponentView, DocumentId, Entity, LayoutViewport, MountedView, RuntimeDocument,
    ScrollOffset, ScrollView, StableNodeId, TextChanged, TextInput,
};
use nana_ui_script::{Bundle, Code};

struct Stage {
    document: RuntimeDocument,
    shaper: NanaTextShaper,
    view: MountedView,
}

impl Stage {
    fn new(view: impl FnOnce() -> AnyView) -> Self {
        let id = DocumentId::allocate();
        let mut document = RuntimeDocument::new(id);
        let view = document.context_mut().mount_view_root(id, view).unwrap();
        Self {
            document,
            shaper: NanaTextShaper::default(),
            view,
        }
    }

    fn frame(&mut self) {
        self.document
            .flush(LayoutViewport::new(480.0, 640.0), &mut self.shaper)
            .unwrap();
    }

    /// Frames until the tree stops changing.
    fn settle(&mut self) {
        for _ in 0..4 {
            self.frame();
        }
    }

    fn all<C: ComponentView>(&self) -> Vec<Entity<C>> {
        let cx = self.document.context();
        let mut nodes: Vec<StableNodeId> = self.view.roots().to_vec();
        let mut found = Vec::new();
        while let Some(node) = nodes.pop() {
            let entity = Entity::<C>::from_stable_id(node);
            if cx.read(entity, |_| ()).is_ok() {
                found.push(entity);
            }
            nodes.extend(cx.world().node(node).unwrap().children.iter().rev());
        }
        found
    }

    fn type_into(&mut self, input: Entity<TextInput>, value: &str) {
        self.document
            .context_mut()
            .update_component(input, |field, cx| {
                field.state.replace_value(value);
                cx.emit(TextChanged {
                    value: field.state.value.clone(),
                    selection: field.state.selection,
                });
            })
            .unwrap();
        self.frame();
    }
}

fn median(rounds: usize, mut run: impl FnMut(usize) -> Duration) -> f64 {
    let mut times: Vec<_> = (0..rounds).map(&mut run).collect();
    times.sort();
    times[rounds / 2].as_secs_f64() * 1000.0
}

fn timed(run: impl FnOnce()) -> Duration {
    let began = Instant::now();
    run();
    began.elapsed()
}

fn measure(name: &str, view: &dyn Fn() -> AnyView) -> Stage {
    let mut kept = None;
    let mount = median(9, |_| {
        kept = None;
        timed(|| {
            let mut stage = Stage::new(view);
            stage.settle();
            kept = Some(stage);
        })
    });
    let mut stage = kept.unwrap();
    let inputs = stage.all::<TextInput>();
    let draft = median(201, |round| {
        timed(|| stage.type_into(inputs[0], &format!("草稿 {round}")))
    });
    let filter = median(51, |round| {
        let query = ["1", "12", "99", ""][round % 4];
        timed(|| stage.type_into(inputs[1], query))
    });
    stage.type_into(inputs[1], "");
    stage.settle();
    let toggle = median(101, |_| {
        let row = stage.all::<Checkbox>()[2];
        timed(|| {
            stage.document.context_mut().toggle_checkbox(row).unwrap();
            stage.frame();
        })
    });
    let list = stage.all::<ScrollView>()[0];
    let mut scroll = |step: f32| {
        median(201, |round| {
            timed(|| {
                let y = step * (round + 1) as f32;
                let cx = stage.document.context_mut();
                cx.scroll_to(list, ScrollOffset { x: 0.0, y }).unwrap();
                stage.frame();
            })
        })
    };
    let (slow, fast) = (scroll(32.0), scroll(150.0));
    println!(
        "| {name} | {mount:.2} | {draft:.3} | {filter:.2} | {toggle:.2} | {slow:.3} | {fast:.2} |"
    );
    stage
}

fn main() {
    let start = median(9, |_| timed(|| drop(ts_script::start().unwrap())));
    println!("engine, Vue, Pinia and the page's scripts: {start:.2} ms\n");
    println!("| ms | mount and load | type | filter | toggle | scroll 1 row | scroll 5 rows |");
    println!("| --- | --- | --- | --- | --- | --- | --- |");
    drop(measure("Rust", &|| ts_script::twin::page().into_any()));

    // Each mount starts its own engine, as an application's one mount does.
    let script = RefCell::new(None);
    let mut stage = measure("TypeScript", &|| {
        let mut script = script.borrow_mut();
        *script = Some(ts_script::start().unwrap());
        script.as_ref().unwrap().view()
    });
    let script = script.take().unwrap();
    // Development reloads text, not what the build compiled.
    let read = Bundle::read(concat!(env!("CARGO_MANIFEST_DIR"), "/dist")).unwrap();
    script.reload(read.clone()).unwrap();
    stage.settle();
    let edit = |round: usize, scripts: bool| {
        let bundle = read.clone();
        let more = |code: &Code| match code {
            Code::Text(text) => format!("{text}\n// {round}").into(),
            Code::Compiled(_) => unreachable!("it was read as text"),
        };
        if scripts {
            let scripts = more(&bundle.scripts);
            Bundle { scripts, ..bundle }
        } else {
            let templates = more(&bundle.templates);
            Bundle {
                templates,
                ..bundle
            }
        }
    };
    let mut reload = |scripts: bool| {
        median(9, |round| {
            let bundle = edit(round, scripts);
            timed(|| {
                script.reload(bundle).unwrap();
                stage.settle();
            })
        })
    };
    let (template, scripts) = (reload(false), reload(true));
    println!("\nreload to laid-out frame: template {template:.2} ms, script {scripts:.2} ms");
}
