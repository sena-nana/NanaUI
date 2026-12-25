//! Attributes that are objects and lists, and events that carry more than a
//! value.

use nana_ui::core::{SelectionGesture, SelectionMode, SelectionModifiers, TooltipPlacement};
use nana_ui::runtime::{
    AccessibilityRole, ActionMenuItem, Breadcrumb, BreadcrumbEvent, BreadcrumbTone, Card,
    ColorChanged, ColorField, ComponentView, Dialog, GpuView, GpuViewMode, HintPlacement,
    MediaTimeMapping, MediaTransportBar, MediaTransportEvent, MenuItemMark, ModalInitialFocus,
    OverlayChanged, OverlayClosing, OverlayHost, Panel, PanelEdge, PanelResized, RangeField,
    RangeTick, RangeTickShape, SettingsCard, SettingsGroup, SidebarRow, SidebarRowState,
    SidebarRowTone, SizeField, SizeFieldChanged, Thumbnail, ThumbnailPick, ThumbnailPoint, Tooltip,
    TreeSelectionRequested, TreeView, Video,
};

use super::*;

fn data() -> Stage {
    let mut stage = Stage::new(Script::builder(parts::BUNDLE, parts::CONTROLS));
    stage.click("数据");
    assert_eq!(stage.errors(), [""; 0]);
    stage
}

impl Stage {
    /// The first `C` of the page: controls have parts of the same types.
    fn one<C: ComponentView, R>(&self, read: impl Fn(&C) -> R) -> R {
        let first = self.all(|_: &C| ())[0].0;
        self.document.context().read(first, read).unwrap()
    }

    fn emit<C: ComponentView>(&mut self, event: impl Send + 'static) {
        let control = self.all(|_: &C| ())[0].0;
        self.document
            .context_mut()
            .update_component(control, |_, cx| cx.emit(event))
            .unwrap();
        self.settle();
    }

    /// The last thing a handler of the page said.
    fn heard(&self) -> String {
        let texts = self.texts();
        let said = texts.iter().find_map(|text| text.strip_prefix("听到"));
        let said = said.unwrap_or_default().rsplit('|');
        said.map(str::to_owned).next().unwrap_or_default()
    }
}

#[test]
fn objects_words_and_lists_reach_their_fields() {
    let mut page = data();
    page.one(|tree: &TreeView| {
        let [root, empty] = &tree.nodes[..] else {
            panic!("{:?}", tree.nodes);
        };
        assert!(root.expanded && root.icon.is_some() && empty.branch);
        assert_eq!((&*root.label, &*root.children[0].label), ("源码", "a"));
        assert!(root.children[1].disabled);
        assert!(tree.selection.is_selected(&"a".into()));
    });
    let path = page.one(|path: &Breadcrumb| path.items.clone());
    let path: Vec<_> = path
        .iter()
        .map(|item| (&*item.label, item.tone, item.interactive))
        .collect();
    use BreadcrumbTone::{Current, Parent};
    let wanted = [
        ("首页", Parent, false),
        ("文档", Parent, true),
        ("本页", Current, false),
    ];
    assert_eq!(path, wanted);
    let color = page.one(|field: &ColorField| field.value);
    assert_eq!(color, [0.2, 0.4, 0.6, 1.0]);
    page.one(|field: &SizeField| {
        assert_eq!(field.value, [640.0, 480.0]);
        let labels: Vec<_> = field.presets.iter().map(|size| &*size.label).collect();
        assert_eq!(labels, ["512 × 512", "全高清"]);
    });
    let sliders = page.all(|slider: &RangeField| slider.ticks.clone());
    let ticks = sliders.iter().find(|(_, ticks)| !ticks.is_empty()).unwrap();
    assert_eq!(ticks.1[0], RangeTick::new(0.5));
    assert_eq!(ticks.1[1].shape, RangeTickShape::Dot);
    assert_eq!(ticks.1[1].color, Some([1.0, 0.0, 0.0, 1.0]));
    page.one(|tip: &Tooltip| {
        let default = nana_ui::core::TooltipConfig::default();
        assert_eq!(tip.config.placement, TooltipPlacement::Top);
        assert_eq!(
            (tip.config.delay_ms, tip.config.gap),
            (0, default.gap),
            "what is left out keeps its default"
        );
    });
    let card = |card: &Card| (card.accessible_name.clone(), card.accessible_role);
    let region = (Some("卡片".into()), Some(AccessibilityRole::Region));
    assert!(page.all(card).iter().any(|(_, card)| *card == region));
    page.one(|dialog: &Dialog| {
        assert_eq!(dialog.initial_focus, ModalInitialFocus::Surface);
        let policy = dialog.close_policy;
        assert!(policy.close_on_escape && !policy.close_on_outside);
    });
    let panel = page.one(|panel: &Panel| (panel.edge, panel.resize_bounds));
    assert_eq!(panel, (PanelEdge::Left, Some((100.0, 400.0))));
    let group = page.one(|group: &SettingsGroup| group.hint_placement);
    let card = page.one(|card: &SettingsCard| card.hint_placement);
    let hints = (Some(HintPlacement::Help), Some(HintPlacement::Below));
    assert_eq!((group, card), hints);
    page.one(|bar: &MediaTransportBar| {
        assert_eq!(bar.markers.len(), 2);
        assert_eq!(
            (bar.markers[1].value, &*bar.markers[1].label),
            (20.0, "副歌")
        );
    });
    let time = MediaTimeMapping::new(Duration::ZERO, 4.0)
        .with_rate(0.5)
        .with_out_point(Some(9.0));
    assert_eq!(page.one(|video: &Video| video.media_time), Some(time));
    page.one(|view: &GpuView| {
        assert_eq!(view.mode, GpuViewMode::Standalone);
        assert_eq!(view.palette.accent, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(view.palette.background, [0.0, 0.0, 0.0, 1.0]);
    });

    // What is bound follows.
    // The size field has menu items of its own.
    let item = |page: &Stage| {
        let mut items = page
            .all(|item: &ActionMenuItem| (item.label.to_string(), item.mark))
            .into_iter();
        let (item, (_, mark)) = items.find(|(_, (label, _))| label == "深色").unwrap();
        (item, mark)
    };
    let mark = |page: &Stage| item(page).1;
    let row = |page: &Stage| page.one(|row: &SidebarRow| (row.state, row.tone));
    assert_eq!(mark(&page), MenuItemMark::Check(false));
    let before = (SidebarRowState::AncestorActive, SidebarRowTone::Warning);
    assert_eq!(row(&page), before);
    let dark = item(&page).0;
    page.document
        .context_mut()
        .activate_node(dark.stable_id())
        .unwrap();
    page.settle();
    assert_eq!(mark(&page), MenuItemMark::Check(true));
    assert_eq!(row(&page).0, SidebarRowState::Active);
    page.click("换树");
    assert_eq!(page.one(|tree: &TreeView| tree.nodes.len()), 1);
    page.click("清空");
    assert!(page.one(|tree: &TreeView| tree.selection.is_empty()));
    assert_eq!(page.errors(), [""; 0]);

    page.click("写错颜色");
    assert_eq!(page.one(|field: &ColorField| field.value), color);
    let errors = page.errors();
    assert!(
        errors.len() == 1 && errors[0].contains("does not take \"reddish\" as `value`"),
        "{errors:?}"
    );
}

#[test]
fn events_arrive_as_plain_objects() {
    let mut page = data();
    let select = |gesture| TreeSelectionRequested {
        id: "src".into(),
        gesture,
    };
    page.emit::<TreeView>(select(SelectionGesture::Move(SelectionModifiers::NONE)));
    let moved = r#"{"type":"move","id":"src","toggle":false,"extend":false}"#;
    assert_eq!(page.heard(), moved);
    let selection = |page: &Stage| {
        page.one(|tree: &TreeView| {
            let selected = tree.selection.is_selected(&"src".into());
            (tree.selection.mode(), selected)
        })
    };
    assert_eq!(selection(&page), (SelectionMode::Single, true));
    page.emit::<TreeView>(select(SelectionGesture::Toggle));
    assert_eq!(selection(&page), (SelectionMode::Multiple, true));

    page.emit::<Breadcrumb>(BreadcrumbEvent { index: 1 });
    assert_eq!(page.heard(), "path 1");

    // The colour comes back as text; a grey keeps the hue it was made with.
    let grey = [0.5, 0.5, 0.5, 1.0];
    let field = page.all(|_: &ColorField| ())[0].0;
    page.document
        .context_mut()
        .update_component(field, |field, cx| {
            (field.value, field.hue, field.sat, field.val) = (grey, 210.0, 0.0, 0.5);
            cx.emit(ColorChanged { value: grey });
        })
        .unwrap();
    page.settle();
    assert_eq!(page.heard(), "#808080");
    assert_eq!(page.one(|field: &ColorField| field.hue), 210.0);

    let value = [1920.0, 1080.0];
    page.emit::<SizeField>(SizeFieldChanged { value });
    assert_eq!(page.heard(), r#"{"value":[1920,1080]}"#);
    assert_eq!(page.one(|field: &SizeField| field.value), value);

    page.emit::<Panel>(PanelResized { width: 240.0 });
    assert_eq!(page.heard(), r#"{"width":240}"#);
    page.emit::<MediaTransportBar>(MediaTransportEvent::Seek(12.5));
    assert_eq!(page.heard(), "seek 12.5");
    page.emit::<MediaTransportBar>(MediaTransportEvent::MenuOpened);
    assert_eq!(page.heard(), "menu-opened");
    page.emit::<Thumbnail>(ThumbnailPick::Press {
        point: ThumbnailPoint { x: 0.25, y: 0.5 },
        modifiers: InputModifiers {
            shift: true,
            ..InputModifiers::default()
        },
    });
    assert_eq!(page.heard(), "0.25,0.5 true");
    page.emit::<Thumbnail>(ThumbnailPick::Hover(None));
    assert_eq!(page.heard(), "leave");

    let root = page.all(|_: &Dialog| ())[0].0.stable_id();
    page.emit::<OverlayHost>(OverlayChanged { active: Some(root) });
    assert_eq!(page.heard(), r#"{"open":true}"#);
    page.emit::<OverlayHost>(OverlayClosing { root });
    assert_eq!(page.heard(), "closing");
    assert_eq!(page.errors(), [""; 0]);
}
