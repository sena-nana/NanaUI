//! A thousand small cards from a run-time template against the same cards
//! written in `view!`: parsing, mounting, updating, scrolling through them,
//! and what they keep in memory.
//!
//! Both sides show the same eight nodes with the same declarations, driven
//! the same way: one signal of data per card. The template reads JSON, the
//! `view!` card a struct; both are built beforehand, and what building the
//! JSON costs is reported apart. Rounds alternate between the two, so a slow
//! moment of the machine lands on both.
//!
//! ```text
//! cargo run -p nana-ui-template --release --example template-benchmark
//! ```

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use nana_ui_headless::{NanaTextShaper, RuntimeDocument};
use nana_ui_runtime::view;
use nana_ui_runtime::view::{AnyView, IntoView, Signal, column, signal, thumbnail};
use nana_ui_runtime::{
    DocumentId, LayoutViewport, MountedView, ScrollOffset, ScrollView, TextureSlotName,
};
use nana_ui_template::{AllowList, Attr, Component, Instance, Limits, Template};
use nana_ui_widgets::view::each_virtual;
use serde_json::{Value, json};

/// Bytes held now, and allocations made so far, by every thread.
static LIVE: AtomicI64 = AtomicI64::new(0);
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

struct Counting;

// SAFETY: every call goes to the system allocator with its arguments
// unchanged; the counters allocate nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size() as i64, Ordering::Relaxed);
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as i64, Ordering::Relaxed);
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const CARDS: usize = 1_000;
const ROUNDS: usize = 15;
const VIEWPORT: (f32, f32) = (1_280.0, 800.0);
const CARD_WIDTH: f32 = 150.0;
const ROW_HEIGHT: f32 = 160.0;

const SOURCE: &str = r#"<template>
  <Column class="tile">
    <AssetImage :asset="asset" class="cover" />
    <Row v-if="asset.fields.episode" class="badge">
      <Text class="badge-text">第 {{ asset.fields.episode }} 集</Text>
    </Row>
    <Text class="name">{{ asset.name }}</Text>
    <Row class="meta">
      <Text class="kind">{{ asset.extension }}</Text>
      <Progress label="进度" :value="asset.progress" class="bar" />
    </Row>
  </Column>
</template>
<style>
.tile { position: relative; width: 150px; height: 150px; gap: 4px; padding: 4px; border-radius: var(--radius-sm); background: var(--bg-elev); }
.cover { width: 142px; height: 90px; }
.badge { position: absolute; top: 8px; right: 8px; padding: 2px 6px; border-radius: 4px; background: var(--bg); }
.badge-text { color: var(--text); font-size: 11px; }
.name { color: var(--text); font-size: 12px; white-space: nowrap; overflow: hidden; }
.meta { gap: 6px; align-items: center; }
.kind { color: var(--text-muted); font-size: 11px; }
.bar { flex: 1; }
</style>
"#;

/// What a `view!` card shows.
#[derive(Clone, PartialEq)]
struct Asset {
    id: String,
    name: String,
    extension: String,
    episode: Option<u32>,
    progress: f64,
}

impl Asset {
    fn new(at: usize, progress: f64) -> Self {
        Self {
            id: format!("asset-{at}"),
            name: format!("素材 {at} 第一版"),
            extension: ["mp4", "png", "wav"][at % 3].to_owned(),
            // Every card has its badge, so every card has all eight nodes.
            episode: Some(at as u32 + 1),
            progress,
        }
    }

    /// The same card as a host hands it to a template.
    fn json(&self) -> Arc<Value> {
        Arc::new(json!({ "asset": {
            "id": self.id, "kind": "video", "name": self.name, "extension": self.extension,
            "size": 1_234_567, "modifiedAt": 1_700_000_000, "rating": 4, "tags": ["a", "b"],
            "progress": self.progress, "fields": { "episode": self.episode },
        }}))
    }
}

fn compiled_card(asset: Signal<Arc<Asset>>) -> impl IntoView {
    view! {
        <style>
            r#"
.tile { position: relative; width: 150px; height: 150px; gap: 4px; padding: 4px; border-radius: theme(radius-sm); background: theme(surface); }
.cover { width: 142px; height: 90px; }
.badge { position: absolute; top: 8px; right: 8px; padding: 2px 6px; border-radius: 4px; background: theme(background); }
.badge-text { color: theme(text); font-size: 11px; }
.name { color: theme(text); font-size: 12px; white-space: nowrap; overflow: hidden; }
.meta { gap: 6px; align-items: center; }
.kind { color: theme(muted); font-size: 11px; }
.bar { flex: 1; }
            "#
        </style>
        <Column class="tile">
            <Thumbnail class="cover" decorative=true resource={asset.with(|asset| TextureSlotName::new(asset.id.clone()))} />
            <Row v-if={asset.with(|asset| asset.episode.is_some())} class="badge">
                <Text class="badge-text">
                    {asset.with(|asset| format!("第 {} 集", asset.episode.unwrap_or_default()))}
                </Text>
            </Row>
            <Text class="name">{asset.with(|asset| asset.name.clone())}</Text>
            <Row class="meta">
                <Text class="kind">{asset.with(|asset| asset.extension.clone())}</Text>
                <Progress label="进度" max=1.0 class="bar" value={asset.with(|asset| asset.progress)} />
            </Row>
        </Column>
    }
}

fn host() -> AllowList {
    let mut allow = AllowList::new();
    allow.data("asset").unwrap();
    for (name, value) in [
        ("--text", "theme(text)"),
        ("--text-muted", "theme(muted)"),
        ("--bg", "theme(background)"),
        ("--bg-elev", "theme(surface)"),
        ("--radius-sm", "theme(radius-sm)"),
    ] {
        allow.variable(name, value).unwrap();
    }
    allow
        .component(
            Component::new("AssetImage", |props| {
                let slot = props
                    .get("asset")
                    .map(|asset| TextureSlotName::new(asset["id"].as_str().unwrap_or_default()));
                props
                    .style(thumbnail(), |image| image.decorative(true).resource(slot))
                    .into_any()
            })
            .attr(Attr::json("asset").reads(["id"])),
        )
        .unwrap();
    allow
}

fn parse() -> Template {
    Template::parse(
        SOURCE,
        &Limits {
            nodes: 40,
            ..Limits::default()
        },
        &host(),
    )
    .unwrap_or_else(|found| panic!("{found:?}"))
}

/// Cards of either kind, and how to change one.
#[derive(Clone)]
enum Cards {
    Template(Template, Arc<Vec<Arc<Value>>>, Arc<Vec<Arc<Value>>>),
    Compiled(Arc<Vec<Arc<Asset>>>, Arc<Vec<Arc<Asset>>>),
}

enum Handle {
    Template(Instance),
    Compiled(Signal<Arc<Asset>>),
}

impl Cards {
    fn name(&self) -> &'static str {
        match self {
            Self::Template(..) => "template",
            Self::Compiled(..) => "view!",
        }
    }

    /// Nodes of one card. A template adds the container it is clipped to.
    fn card_nodes(&self) -> usize {
        match self {
            Self::Template(..) => 9,
            Self::Compiled(..) => 8,
        }
    }

    fn card(&self, at: usize) -> (AnyView, Handle) {
        match self {
            Self::Template(template, data, _) => {
                let instance = Instance::new(template, Arc::clone(&data[at])).unwrap();
                (instance.view(), Handle::Template(instance))
            }
            Self::Compiled(data, _) => {
                let asset = signal(Arc::clone(&data[at]));
                (compiled_card(asset).into_any(), Handle::Compiled(asset))
            }
        }
    }

    /// Give card `at` the other of its two progress values.
    fn change(&self, handle: &Handle, at: usize, second: bool) {
        match (self, handle) {
            (Self::Template(_, first, other), Handle::Template(instance)) => {
                let data = if second { other } else { first };
                instance.update(Arc::clone(&data[at])).unwrap();
            }
            (Self::Compiled(first, other), Handle::Compiled(asset)) => {
                let data = if second { other } else { first };
                asset.set(Arc::clone(&data[at]));
            }
            _ => unreachable!("a handle belongs to its own cards"),
        }
    }
}

struct Page {
    document: RuntimeDocument,
    shaper: NanaTextShaper,
}

impl Page {
    fn new() -> Self {
        Self {
            document: RuntimeDocument::new(DocumentId::allocate()),
            shaper: NanaTextShaper::default(),
        }
    }

    fn show<V: IntoView>(&mut self, view: impl FnOnce() -> V) -> MountedView {
        let id = self.document.document();
        self.document
            .context_mut()
            .mount_view_root(id, view)
            .unwrap()
    }

    fn frame(&mut self) {
        let viewport = LayoutViewport::new(VIEWPORT.0, VIEWPORT.1);
        self.document.flush(viewport, &mut self.shaper).unwrap();
    }

    fn nodes(&self) -> usize {
        self.document.context().world().len()
    }
}

/// What one round measured, in the order of [`MEASURES`].
type Round = Vec<f64>;

const MEASURES: [(&str, &str); 12] = [
    ("mount 1000 cards", "ms"),
    ("first frame of 1000 cards", "ms"),
    ("allocations to mount", "/card"),
    ("memory held by shown cards", "KB/card"),
    ("change 1000 cards, no frame", "ms"),
    ("change 1000 cards, with frame", "ms"),
    ("change 1 card, with frame", "ms"),
    ("unmount 1000 cards", "ms"),
    ("scroll by row: median frame", "ms"),
    ("scroll by row: 95th percentile", "ms"),
    ("scroll by page: median frame", "ms"),
    ("scroll by page: 95th percentile", "ms"),
];

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1e3
}

fn timed(work: impl FnOnce()) -> f64 {
    let started = Instant::now();
    work();
    millis(started.elapsed())
}

/// Every node of one card as it is laid out and painted. The comparison only
/// means something while both sides show the same.
fn drawn(cards: &Cards) -> Vec<String> {
    let mut page = Page::new();
    let mounted = page.show(|| cards.card(0).0);
    page.frame();
    let world = page.document.context().world();
    let mut nodes = mounted.roots().to_vec();
    if cards.card_nodes() == 9 {
        nodes = world.node(nodes[0]).unwrap().children;
    }
    let mut lines = Vec::new();
    while let Some(id) = nodes.pop() {
        nodes.extend(world.node(id).unwrap().children);
        lines.push(format!(
            "{:?} {:?} {:?}",
            world.text(id),
            world.layout_box(id),
            world.computed_style(id)
        ));
    }
    lines
}

/// All cards at once in one column, as if nothing were virtualised.
fn measure_page(cards: &Cards, round: &mut Round) {
    let mut page = Page::new();
    page.frame();
    let live = LIVE.load(Ordering::Relaxed);
    let allocations = ALLOCATIONS.load(Ordering::Relaxed);
    let mut handles = Vec::with_capacity(CARDS);
    let mut mounted = None;
    round.push(timed(|| {
        mounted = Some(page.show(|| {
            let views: Vec<AnyView> = (0..CARDS)
                .map(|at| {
                    let (view, handle) = cards.card(at);
                    handles.push(handle);
                    view
                })
                .collect();
            column().children(views)
        }));
    }));
    let made = ALLOCATIONS.load(Ordering::Relaxed) - allocations;
    round.push(timed(|| page.frame()));
    assert_eq!(
        page.nodes(),
        CARDS * cards.card_nodes() + 1,
        "{}",
        cards.name()
    );
    round.push(made as f64 / CARDS as f64);
    let held = LIVE.load(Ordering::Relaxed) - live;
    round.push(held as f64 / CARDS as f64 / 1024.0);

    let change = |second: bool| {
        for (at, handle) in handles.iter().enumerate() {
            cards.change(handle, at, second);
        }
    };
    round.push(timed(|| {
        change(true);
        page.document.context_mut().flush_reactive().unwrap();
    }));
    page.frame();
    round.push(timed(|| {
        change(false);
        page.frame();
    }));
    round.push(timed(|| {
        cards.change(&handles[CARDS / 2], CARDS / 2, true);
        page.frame();
    }));
    round.push(timed(|| {
        mounted
            .take()
            .unwrap()
            .unmount(page.document.context_mut())
            .unwrap();
        page.frame();
    }));
    black_box(&page.document);
}

/// The cards in a virtual grid, scrolled from top to bottom in steps of
/// `step`: every frame builds the cards that come into view and drops those
/// that leave.
fn measure_scroll(cards: &Cards, step: f32, round: &mut Round) {
    let mut page = Page::new();
    let grid = cards.clone();
    let mounted = page.show(move || {
        let items = signal((0..CARDS).collect::<Vec<usize>>());
        each_virtual(
            items,
            |at| *at,
            ROW_HEIGHT,
            move |at: usize| grid.card(at).0,
        )
        .grid(CARD_WIDTH, 8.0)
        .width(VIEWPORT.0)
        .height(VIEWPORT.1)
    });
    let scroll = mounted.root::<ScrollView>().unwrap();
    // The list learns its size from the first frame and fills up after it.
    for _ in 0..4 {
        page.frame();
    }
    let columns = ((VIEWPORT.0 + 8.0) / (CARD_WIDTH + 8.0)).floor();
    let end = (CARDS as f32 / columns).ceil() * ROW_HEIGHT - VIEWPORT.1;
    let mut frames = Vec::new();
    let mut offset = 0.0;
    while offset < end {
        offset += step;
        frames.push(timed(|| {
            page.document
                .context_mut()
                .scroll_to(scroll, ScrollOffset { x: 0.0, y: offset })
                .unwrap();
            page.frame();
        }));
        let shown = page.nodes();
        assert!(
            (VIEWPORT.1 / ROW_HEIGHT * columns) as usize * cards.card_nodes() <= shown
                && shown < CARDS * 4,
            "{shown} nodes for {} at {offset}",
            cards.name()
        );
    }
    frames.sort_by(f64::total_cmp);
    round.push(frames[frames.len() / 2]);
    round.push(frames[(frames.len() * 95 / 100).min(frames.len() - 1)]);
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    if cfg!(debug_assertions) {
        println!("unoptimised build: these numbers mean nothing");
    }
    let assets =
        |progress| -> Vec<Asset> { (0..CARDS).map(|at| Asset::new(at, progress)).collect() };
    let (first, other) = (assets(0.25), assets(0.75));
    let json = |assets: &[Asset]| Arc::new(assets.iter().map(Asset::json).collect::<Vec<_>>());
    let shared =
        |assets: &[Asset]| Arc::new(assets.iter().cloned().map(Arc::new).collect::<Vec<_>>());

    let parses: Vec<f64> = (0..200)
        .map(|_| timed(|| drop(black_box(parse()))))
        .collect();
    let builds: Vec<f64> = (0..20)
        .map(|_| timed(|| drop(black_box(json(&first)))))
        .collect();
    let live = LIVE.load(Ordering::Relaxed);
    let template = parse();
    let template_bytes = LIVE.load(Ordering::Relaxed) - live;
    println!(
        "parse the file ({} bytes): {:.3} ms",
        SOURCE.len(),
        median(parses)
    );
    println!("hold it parsed: {:.1} KB", template_bytes as f64 / 1024.0);
    println!("build the JSON of 1000 cards: {:.3} ms", median(builds));

    let sides = [
        Cards::Template(template, json(&first), json(&other)),
        Cards::Compiled(shared(&first), shared(&other)),
    ];
    assert_eq!(drawn(&sides[0]), drawn(&sides[1]), "the cards differ");
    let mut rounds: [Vec<Round>; 2] = [Vec::new(), Vec::new()];
    for number in 0..=ROUNDS {
        for turn in 0..2 {
            let side = (number + turn) % 2;
            let mut round = Round::new();
            measure_page(&sides[side], &mut round);
            measure_scroll(&sides[side], ROW_HEIGHT, &mut round);
            measure_scroll(&sides[side], VIEWPORT.1, &mut round);
            // The first round warms caches and fonts.
            if number > 0 {
                rounds[side].push(round);
            }
        }
    }

    println!(
        "\n{:<34}{:>11}{:>11}{:>8}   (median of {ROUNDS}; best in brackets)",
        "",
        sides[0].name(),
        sides[1].name(),
        "ratio"
    );
    for (at, (what, unit)) in MEASURES.iter().enumerate() {
        let column = |side: usize| -> Vec<f64> { rounds[side].iter().map(|r| r[at]).collect() };
        let best = |side: usize| column(side).into_iter().fold(f64::INFINITY, f64::min);
        let (template, compiled) = (median(column(0)), median(column(1)));
        println!(
            "{:<34}{template:>11.3}{compiled:>11.3}{:>7.2}x   [{:.3} / {:.3}] {unit}",
            what,
            template / compiled,
            best(0),
            best(1),
        );
    }
}
