//! Where a text area is scrolled to over whole frames: only what asked for a
//! place once it was laid out decides what stays.

use std::sync::Arc;

use nana_ui_headless::RuntimeDocument;
use nana_ui_runtime::{
    DocumentId, Entity, LayoutViewport, LengthSpec, MeasureTextShaper, MutationQueue, ScrollOffset,
    StableNodeId, Stack, TextArea, TextSelection,
};

fn lines(count: usize) -> String {
    let lines: Vec<_> = (0..count).map(|line| format!("line{line}")).collect();
    lines.join("\n")
}

struct Desk {
    page: RuntimeDocument,
    document: DocumentId,
    area: Entity<TextArea>,
}

impl Desk {
    fn new(mut area: TextArea) -> Self {
        let document = DocumentId::new(1).unwrap();
        let mut page = RuntimeDocument::new(document);
        let context = page.context_mut();
        let root = context
            .create_component(document, Stack::fill_column(0.0))
            .unwrap();
        let layout = Arc::make_mut(&mut area.style.layout);
        layout.width = Some(LengthSpec::Fill);
        layout.height = Some(LengthSpec::Percent(80.0));
        let area = context.create_component(document, area).unwrap();
        let mut mutations = MutationQueue::new();
        mutations.insert(root.stable_id(), area.stable_id(), None);
        context.commit_mutations(mutations).unwrap();
        Self {
            page,
            document,
            area,
        }
    }

    fn frame(&mut self, height: f32) {
        self.page
            .flush(LayoutViewport::new(400.0, height), &mut MeasureTextShaper)
            .unwrap();
    }

    fn focus(&mut self, node: StableNodeId) {
        let document = self.document;
        self.page.context_mut().focus_node(document, node).unwrap();
    }

    fn drawn(&self) -> f32 {
        let world = self.page.context().world();
        world.scroll_offset(self.area.stable_id()).unwrap().y
    }

    fn furthest(&self) -> f32 {
        let world = self.page.context().world();
        world
            .scroll_metrics(self.area.stable_id())
            .unwrap()
            .clamp(ScrollOffset { x: 0.0, y: 1.0e9 })
            .y
    }
}

/// The caret needed scrolling to only while the window was still small.
#[test]
fn an_editor_opening_with_focus_shows_its_start_once_the_caret_fits() {
    let mut area = TextArea::new(lines(100));
    area.state.selection = TextSelection::caret(lines(10).len());
    let mut desk = Desk::new(area);
    desk.focus(desk.area.stable_id());
    for height in [1.0, 60.0, 200.0, 700.0] {
        desk.frame(height);
    }
    assert_eq!(desk.drawn(), 0.0);
}

#[test]
fn live_output_without_focus_follows_its_end() {
    let mut area = TextArea::new(lines(100));
    area.scroll_offset = ScrollOffset { x: 0.0, y: 1.0e9 };
    let mut desk = Desk::new(area);
    desk.frame(300.0);
    let area = desk.area;
    for count in [120, 140] {
        desk.page
            .context_mut()
            .update_component(area, |area, _| area.state.value = lines(count).into())
            .unwrap();
        desk.frame(300.0);
        assert!(desk.furthest() > 700.0);
        assert_eq!(desk.drawn(), desk.furthest());
    }
}
