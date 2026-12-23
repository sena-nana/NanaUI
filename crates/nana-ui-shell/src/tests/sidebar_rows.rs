use crate::view::*;
use crate::{SidebarRow, SidebarRowIcon};
use nana_ui_runtime::__framework::test_input::{Gesture, KeyFixture, TestInput};
use nana_ui_runtime::__framework::view::node::{AnyView, IntoView};
use nana_ui_runtime::icons::Icons;
use nana_ui_runtime::view::{
    EntityRef, button, column, entity_ref, icon_button, widget, with_refs,
};
use nana_ui_runtime::{
    AppContext, Button, DocumentId, IconButton, InputModifiers, LayoutViewport, StableNodeId, Text,
};

struct Fixture {
    cx: AppContext,
    input: TestInput,
    doc: DocumentId,
    before: StableNodeId,
    row: StableNodeId,
    tool: StableNodeId,
    after: StableNodeId,
}

impl Fixture {
    fn new(row: impl Fn(EntityRef<IconButton>) -> AnyView) -> Self {
        let mut cx = crate::tests::context();
        let doc = DocumentId::new(1).unwrap();
        let root = cx
            .create_component(doc, nana_ui_runtime::Stack::column(0.0))
            .unwrap();
        let (_, (before, tool, after)) = cx
            .mount_view(root.stable_id(), || {
                let tool_ref = entity_ref::<IconButton>();
                let before = entity_ref::<Button>();
                let after = entity_ref::<Button>();
                let view = column().children((
                    button("前").entity_ref(before),
                    row(tool_ref),
                    button("后").entity_ref(after),
                ));
                with_refs(view, (before, tool_ref, after))
            })
            .unwrap();
        let tool = tool.stable_id();
        let row = cx.world().parent_id(tool).unwrap();
        let mut fixture = Self {
            cx,
            input: TestInput::default(),
            doc,
            before: before.stable_id(),
            row,
            tool,
            after: after.stable_id(),
        };
        fixture.layout();
        fixture
    }

    fn layout(&mut self) {
        self.cx
            .layout_document(self.doc, LayoutViewport::new(320.0, 240.0))
            .unwrap();
        self.cx.rebuild_hit_test(self.doc);
    }

    fn tab(&mut self) -> Option<StableNodeId> {
        self.tab_with(false)
    }

    fn back_tab(&mut self) -> Option<StableNodeId> {
        self.tab_with(true)
    }

    fn tab_with(&mut self, shift: bool) -> Option<StableNodeId> {
        self.input
            .dispatch(
                &mut self.cx,
                self.doc,
                &Gesture::from(KeyFixture {
                    pressed: true,
                    key: "Tab".into(),
                    code: "Tab".into(),
                    text: None,
                    repeat: false,
                    modifiers: InputModifiers {
                        shift,
                        ..InputModifiers::default()
                    },
                }),
            )
            .unwrap();
        self.layout();
        self.cx.world().focused(self.doc)
    }

    fn hidden(&self) -> bool {
        self.cx.world().node_style(self.tool).unwrap().layout.hidden
    }

    fn opacity(&self) -> Option<f32> {
        self.cx
            .world()
            .node_style(self.tool)
            .unwrap()
            .layout
            .opacity
    }

    fn trailing(&self) -> Option<StableNodeId> {
        match self
            .cx
            .world()
            .widget_visual_as::<nana_ui_runtime::ListItemVisual>(self.row)
        {
            Some(visual) => visual.trailing,
            None => panic!("row should draw as a list item"),
        }
    }

    fn hover(&mut self, target: Option<StableNodeId>) {
        self.cx.set_pointer_hover(self.doc, 1, target).unwrap();
        self.layout();
    }
}

fn pin(tool: EntityRef<IconButton>) -> impl IntoView {
    icon_button(Icons::Close, "固定").entity_ref(tool)
}

#[test]
fn sidebar_row_tools_follow_focus_so_tab_reaches_them() {
    let mut f = Fixture::new(|tool| {
        widget(SidebarRow::new("着色器"))
            .tools(pin(tool))
            .into_any()
    });
    assert!(f.hidden());
    assert_eq!(
        f.cx.world().text(f.row),
        Some("着色器"),
        "yielded row tools at rest must not erase SidebarRow label"
    );
    assert_eq!(f.tab(), Some(f.before));
    assert_eq!(f.tab(), Some(f.row));
    assert!(!f.hidden());
    assert_eq!(f.trailing(), Some(f.tool));
    assert_eq!(f.cx.world().text(f.row), Some("着色器"));
    assert_eq!(f.tab(), Some(f.tool));
    assert_eq!(f.tab(), Some(f.after));
    assert!(f.hidden());
    assert_eq!(f.cx.world().text(f.row), Some("着色器"));
}

#[test]
fn sidebar_row_tools_replace_trailing_slot_on_focus_and_hover() {
    let mut f = Fixture::new(|tool| {
        widget(SidebarRow::new("会话标题"))
            .leading(widget(SidebarRowIcon::new(Icons::File)))
            .trailing(widget(Text::new("5d")))
            .tools(pin(tool))
            .into_any()
    });
    let trailing_id =
        f.cx.world()
            .node(f.row)
            .unwrap()
            .children
            .iter()
            .copied()
            .find(|&id| f.cx.world().text(id) == Some("5d"))
            .expect("trailing text node");
    let trailing_hidden = |f: &Fixture| f.cx.world().node_style(trailing_id).unwrap().layout.hidden;

    assert!(f.hidden());
    assert!(!trailing_hidden(&f));
    assert_eq!(f.cx.world().text(f.row), Some("会话标题"));
    assert_eq!(f.trailing(), Some(trailing_id));

    assert_eq!(f.tab(), Some(f.before));
    assert_eq!(f.tab(), Some(f.row));
    assert!(!f.hidden());
    assert!(trailing_hidden(&f));
    assert_eq!(f.cx.world().text(f.row), Some("会话标题"));
    assert_eq!(f.trailing(), Some(f.tool));

    assert_eq!(f.tab(), Some(f.tool));
    assert!(!f.hidden());
    assert!(trailing_hidden(&f));
    assert_eq!(f.cx.world().text(f.row), Some("会话标题"));

    assert_eq!(f.tab(), Some(f.after));
    assert!(f.hidden());
    assert!(!trailing_hidden(&f));
    assert_eq!(f.cx.world().text(f.row), Some("会话标题"));
    assert_eq!(f.trailing(), Some(trailing_id));

    f.hover(Some(f.row));
    assert!(!f.hidden());
    assert!(trailing_hidden(&f));
    assert_eq!(f.cx.world().text(f.row), Some("会话标题"));
    assert_eq!(f.trailing(), Some(f.tool));

    f.hover(None);
    assert!(f.hidden());
    assert!(!trailing_hidden(&f));
    assert_eq!(f.cx.world().text(f.row), Some("会话标题"));
    assert_eq!(f.trailing(), Some(trailing_id));
}
