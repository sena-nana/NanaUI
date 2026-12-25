use crate::area_layout::{AreaBox, AreaPart};
use crate::{
    AreaAxis, AreaCapabilities, AreaChange, AreaChrome, AreaEditorSelect, AreaLayout,
    AreaLayoutChanged, AreaLayoutModel,
};
use nana_ui_runtime::view::widget;
use nana_ui_runtime::{
    AppContext, Button, DocumentId, Entity, LengthSpec, RadiusTier, Select, SelectChanged,
    SemanticColorRole, StableNodeId,
};
use std::sync::Mutex;

#[test]
#[cfg(feature = "area-layout")]
fn area_layout_names_its_areas_with_the_application_labels() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let root = context
        .create_component(document, nana_ui_runtime::Stack::fill_column(0.0))
        .unwrap();
    let mut model = AreaLayoutModel::single("left", "outliner");
    assert!(model.split("left", AreaAxis::Horizontal, 0.25, "right"));
    model.set_editor("right", "viewport");
    let saved = model.to_json();
    context
        .mount_view(root.stable_id(), move || {
            widget(AreaLayout::new(model.clone()).labels([("outliner", "大纲")])).children((
                widget(nana_ui_runtime::Text::new("outliner")).key("left"),
                widget(nana_ui_runtime::Text::new("viewport")).key("right"),
            ))
        })
        .unwrap();
    let layout = Entity::<AreaLayout>::from_stable_id(
        context.world().node(root.stable_id()).unwrap().children[0],
    );
    let regions = |context: &mut AppContext| {
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(400.0, 300.0))
            .unwrap();
        let mut labels: Vec<String> = context
            .world()
            .project_accessibility(document)
            .into_iter()
            .filter(|n| n.role == nana_ui_runtime::AccessibilityRole::Region)
            .filter_map(|n| n.label.map(|l| l.to_string()))
            .collect();
        labels.sort();
        labels
    };
    // a labelled editor is called by its label, another by its id
    assert_eq!(regions(&mut context), ["viewport", "大纲"]);
    // a new language: new labels, the same layout
    AreaLayout::set_labels(
        &mut context,
        layout,
        [("outliner", "Outliner"), ("viewport", "Viewport")],
    )
    .unwrap();
    assert_eq!(regions(&mut context), ["Outliner", "Viewport"]);
    assert_eq!(context.read(layout, |l| l.model.to_json()).unwrap(), saved);
}

#[test]
#[cfg(feature = "area-layout")]
fn area_layout_chrome_paints_every_frame_and_header() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let root = context
        .create_component(document, nana_ui_runtime::Stack::fill_column(0.0))
        .unwrap();
    let mut model = AreaLayoutModel::single("left", "outliner");
    assert!(model.split("left", AreaAxis::Horizontal, 0.25, "right"));
    let chrome = AreaChrome {
        frame_radius: RadiusTier::Lg,
        header_background: SemanticColorRole::Surface,
        header_divider: true,
        header_height: Some(28.0),
        collapsed_width: None,
    };
    context
        .mount_view(root.stable_id(), move || {
            widget(AreaLayout::new(model.clone()).gap(4.0).chrome(chrome)).children((
                widget(nana_ui_runtime::Text::new("outliner")).key("left"),
                widget(nana_ui_runtime::Text::new("viewport")).key("right"),
            ))
        })
        .unwrap();
    context
        .layout_document(document, nana_ui_runtime::LayoutViewport::new(400.0, 300.0))
        .unwrap();
    let layout = Entity::<AreaLayout>::from_stable_id(
        context.world().node(root.stable_id()).unwrap().children[0],
    );
    let parts = nana_ui_runtime::__framework::cx_assembled_slot::<crate::area_layout::AreaParts>(
        &context,
        layout.stable_id(),
    )
    .unwrap()
    .nodes
    .clone();
    let style = |context: &AppContext, id| {
        context
            .read(Entity::<AreaBox>::from_stable_id(id), |b| b.style.clone())
            .unwrap()
    };
    let mut areas = 0;
    for part in parts {
        if let AreaPart::Area { frame, header, .. } = part {
            areas += 1;
            assert_eq!(style(&context, frame).radius_tier(), Some(RadiusTier::Lg));
            let header = style(&context, header);
            assert_eq!(header.background_role(), Some(SemanticColorRole::Surface));
            assert_eq!(header.border_role(), Some(SemanticColorRole::BorderSoft));
            assert_eq!(
                header.layout.border_sides.bottom_width,
                Some(nana_ui_core::HAIRLINE)
            );
            assert_eq!(header.layout.border_width, Some(0.0));
            assert_eq!(header.layout.height, Some(LengthSpec::Px(28.0)));
            assert_eq!(header.control_height_step(), None);
        }
    }
    assert_eq!(areas, 2);
}

#[test]
#[cfg(feature = "area-layout")]
fn area_layout_places_editor_contents_and_switches_them_from_the_header() {
    static HEARD: Mutex<Vec<AreaChange>> = Mutex::new(Vec::new());
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let root = context
        .create_component(document, nana_ui_runtime::Stack::fill_column(0.0))
        .unwrap();
    let mut model = AreaLayoutModel::single("left", "outliner");
    assert!(model.split("left", AreaAxis::Horizontal, 0.25, "right"));
    model.set_editor("right", "viewport");
    context
        .mount_view(root.stable_id(), move || {
            widget(
                AreaLayout::new(model.clone())
                    .labels([("outliner", "大纲")])
                    .editor_select(AreaEditorSelect::new(["outliner", "viewport", "notes"])),
            )
            .on(|e: &AreaLayoutChanged| HEARD.lock().unwrap().push(e.change.clone()))
            .children((
                widget(nana_ui_runtime::Text::new("outliner")).key("editor:outliner"),
                widget(nana_ui_runtime::Text::new("Outliner")).key("editor:outliner:header"),
                widget(nana_ui_runtime::Text::new("viewport")).key("editor:viewport"),
                widget(nana_ui_runtime::Text::new("notes")).key("editor:notes"),
            ))
        })
        .unwrap();
    let layout = Entity::<AreaLayout>::from_stable_id(
        context.world().node(root.stable_id()).unwrap().children[0],
    );
    let relayout = |context: &mut AppContext| {
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(402.0, 300.0))
            .unwrap();
    };
    relayout(&mut context);
    let take = || std::mem::take(&mut *HEARD.lock().unwrap());
    let keyed = |context: &AppContext, key: &str| {
        context
            .assembled_child(layout.stable_id(), key)
            .expect("keyed child")
    };
    let parts = |context: &AppContext| {
        nana_ui_runtime::__framework::cx_assembled_slot::<crate::area_layout::AreaParts>(
            context,
            layout.stable_id(),
        )
        .cloned()
        .unwrap()
    };
    let area = |context: &AppContext, id: &str| {
        parts(context)
            .nodes
            .into_iter()
            .find_map(|part| match part {
                crate::area_layout::AreaPart::Area {
                    id: area,
                    header,
                    content,
                    select,
                    ..
                } if area == id => Some((header, content, select.expect("a select"))),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no area {id}"))
    };
    let holder = |context: &AppContext, key: &str| {
        let parent = context.world().parent_id(keyed(context, key));
        parts(context)
            .nodes
            .into_iter()
            .find_map(|part| match part {
                crate::area_layout::AreaPart::Area {
                    id,
                    header,
                    content,
                    ..
                } if parent == Some(content) || parent == Some(header) => Some(id),
                _ => None,
            })
    };

    // each editor's content and header sit in the area showing it, after its select
    assert_eq!(holder(&context, "editor:outliner").as_deref(), Some("left"));
    assert_eq!(
        holder(&context, "editor:viewport").as_deref(),
        Some("right")
    );
    assert_eq!(holder(&context, "editor:notes"), None, "no area shows it");
    let (header, _, select) = area(&context, "left");
    assert_eq!(
        context.world().node(header).unwrap().children,
        [select, keyed(&context, "editor:outliner:header")]
    );
    let (options, value, label) = context
        .read(Entity::<Select>::from_stable_id(select), |s| {
            (s.options.clone(), s.value.clone(), s.label.clone())
        })
        .unwrap();
    assert_eq!(
        options
            .iter()
            .map(|o| (&*o.value, &*o.label))
            .collect::<Vec<_>>(),
        [
            ("outliner", "大纲"),
            ("viewport", "viewport"),
            ("notes", "notes")
        ],
        "named by the labels, else by id"
    );
    assert_eq!(value.as_deref(), Some("outliner"));
    assert_eq!(label.as_deref(), Some("编辑器类型"));

    // a split-off area shows the same editor, whose content stays where it is
    let new = AreaLayout::split_area(&mut context, layout, "right", AreaAxis::Vertical, 0.5)
        .unwrap()
        .unwrap();
    relayout(&mut context);
    assert_eq!(
        holder(&context, "editor:viewport").as_deref(),
        Some("right")
    );
    let (_, content, _) = area(&context, &new);
    assert!(context.world().node(content).unwrap().children.is_empty());
    // switching it to another editor brings that one's content
    assert!(AreaLayout::set_editor(&mut context, layout, &new, "notes").unwrap());
    relayout(&mut context);
    assert_eq!(holder(&context, "editor:notes"), Some(new.clone()));
    take();

    // choosing an editor in a header's select moves its content there
    let (_, _, select) = area(&context, &new);
    context
        .update_component(Entity::<Select>::from_stable_id(select), |_, cx| {
            cx.emit(SelectChanged {
                value: "viewport".into(),
            })
        })
        .unwrap();
    relayout(&mut context);
    assert_eq!(take(), [AreaChange::Editor { area: new.clone() }]);
    assert_eq!(
        context
            .read(layout, |l| l.model.area(&new).unwrap().editor.clone())
            .unwrap(),
        "viewport"
    );
    assert_eq!(holder(&context, "editor:viewport"), Some(new.clone()));
    assert_eq!(holder(&context, "editor:notes"), None);
    let value = context
        .read(Entity::<Select>::from_stable_id(select), |s| {
            s.value.clone()
        })
        .unwrap();
    assert_eq!(value.as_deref(), Some("viewport"));

    // a maximized area showing it takes it while the other is hidden
    AreaLayout::toggle_maximized(&mut context, layout, Some("right")).unwrap();
    relayout(&mut context);
    assert_eq!(
        holder(&context, "editor:viewport").as_deref(),
        Some("right")
    );
    AreaLayout::toggle_maximized(&mut context, layout, None).unwrap();
    relayout(&mut context);
    assert_eq!(holder(&context, "editor:viewport"), Some(new.clone()));

    // no select: the headers hold the application's controls alone
    AreaLayout::set_editor_select(&mut context, layout, None).unwrap();
    relayout(&mut context);
    let header = area_header(&context, layout, "left");
    assert_eq!(
        context.world().node(header).unwrap().children,
        [keyed(&context, "editor:outliner:header")]
    );
    assert!(!context.world().contains(select));
}

/// `id`'s header node in `layout`.
#[cfg(feature = "area-layout")]
fn area_header(context: &AppContext, layout: Entity<crate::AreaLayout>, id: &str) -> StableNodeId {
    nana_ui_runtime::__framework::cx_assembled_slot::<crate::area_layout::AreaParts>(
        context,
        layout.stable_id(),
    )
    .unwrap()
    .nodes
    .iter()
    .find_map(|part| match part {
        crate::area_layout::AreaPart::Area {
            id: area, header, ..
        } if area == id => Some(*header),
        _ => None,
    })
    .expect("the area")
}

#[test]
#[cfg(feature = "area-layout")]
fn area_layout_resizes_splits_joins_maximizes_and_keeps_contents() {
    use nana_ui_input::{InputPayload, PointerInput, PointerPhase};

    static HEARD: Mutex<Vec<AreaChange>> = Mutex::new(Vec::new());
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let root = context
        .create_component(document, nana_ui_runtime::Stack::fill_column(0.0))
        .unwrap();
    let mut model = AreaLayoutModel::single("left", "outliner");
    assert!(model.split("left", AreaAxis::Horizontal, 0.25, "right"));
    model.set_editor("right", "viewport");
    context
        .mount_view(root.stable_id(), move || {
            widget(AreaLayout::new(model.clone()).min_size(40.0))
                .on(|e: &AreaLayoutChanged| HEARD.lock().unwrap().push(e.change.clone()))
                .children((
                    widget(nana_ui_runtime::Text::new("outliner")).key("left"),
                    widget(nana_ui_runtime::Text::new("Outliner")).key("left:header"),
                    widget(nana_ui_runtime::Text::new("viewport")).key("right"),
                    widget(nana_ui_runtime::Text::new("notes")).key("area-9"),
                ))
        })
        .unwrap();
    let layout = Entity::<AreaLayout>::from_stable_id(
        context.world().node(root.stable_id()).unwrap().children[0],
    );
    let relayout = |context: &mut AppContext| {
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(402.0, 300.0))
            .unwrap();
        context.rebuild_hit_test(document);
    };
    relayout(&mut context);
    let take = || std::mem::take(&mut *HEARD.lock().unwrap());
    let keyed = |context: &AppContext, key: &str| {
        context
            .assembled_child(layout.stable_id(), key)
            .expect("keyed child")
    };
    let parts = |context: &AppContext| {
        nana_ui_runtime::__framework::cx_assembled_slot::<crate::area_layout::AreaParts>(
            context,
            layout.stable_id(),
        )
        .cloned()
        .unwrap()
    };
    let area = |context: &AppContext, id: &str| {
        parts(context)
            .nodes
            .into_iter()
            .find_map(|part| match part {
                crate::area_layout::AreaPart::Area {
                    id: area,
                    frame,
                    header,
                    content,
                    corners,
                    ..
                } if area == id => Some((frame, header, content, corners)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no area {id}"))
    };
    let frame_box = |context: &AppContext, id: &str| {
        nana_ui_runtime::__framework::world_component_layout_box(
            context.world(),
            area(context, id).0,
        )
        .unwrap()
    };
    let center = |b: nana_ui_runtime::LayoutBox| (b.x + b.width / 2.0, b.y + b.height / 2.0);
    let ratio = |context: &AppContext| match context.read(layout, |l| l.model.root.clone()).unwrap()
    {
        crate::AreaNode::Split { ratio, .. } => ratio,
        crate::AreaNode::Area { .. } => panic!("not split"),
    };

    // contents and headers sit in their areas; a content without an area waits hidden
    let (_, header, content, _) = area(&context, "left");
    assert_eq!(
        context.world().parent_id(keyed(&context, "left")),
        Some(content)
    );
    assert_eq!(
        context.world().parent_id(keyed(&context, "left:header")),
        Some(header)
    );
    let notes = keyed(&context, "area-9");
    let stash = parts(&context).stash;
    assert_eq!(context.world().parent_id(notes), Some(stash));
    let left = frame_box(&context, "left");
    let right = frame_box(&context, "right");
    assert_eq!((left.x, left.width), (0.0, 100.0), "a quarter of 400 px");
    assert_eq!((right.x, right.width), (102.0, 300.0));

    let mut input = nana_ui_runtime::HeadlessInput::bind(&mut context, document);
    let mouse = |phase, (x, y): (f32, f32)| InputPayload::Pointer(PointerInput::mouse(phase, x, y));

    // the divider drags; each side keeps the minimum
    let bar = parts(&context)
        .nodes
        .iter()
        .find_map(|part| match part {
            crate::area_layout::AreaPart::Split { bar, .. } => Some(*bar),
            _ => None,
        })
        .unwrap();
    let grab = center(
        nana_ui_runtime::__framework::world_component_layout_box(context.world(), bar).unwrap(),
    );
    // the divider grabs a few px either side of its 2 px seam
    let beside = (grab.0 + 2.5, grab.1);
    assert!(beside.0 > right.x, "over the viewport's edge");
    input
        .route(&mut context, mouse(PointerPhase::Down, beside))
        .unwrap();
    input
        .route(&mut context, mouse(PointerPhase::Move, (201.0, grab.1)))
        .unwrap();
    input
        .route(&mut context, mouse(PointerPhase::Up, (201.0, grab.1)))
        .unwrap();
    assert_eq!(ratio(&context), 0.5);
    assert_eq!(take(), [AreaChange::Resized]);
    relayout(&mut context);
    assert_eq!(frame_box(&context, "left").width, 200.0);
    let grab = center(
        nana_ui_runtime::__framework::world_component_layout_box(context.world(), bar).unwrap(),
    );
    input
        .route(&mut context, mouse(PointerPhase::Down, grab))
        .unwrap();
    input
        .route(&mut context, mouse(PointerPhase::Move, (3.0, grab.1)))
        .unwrap();
    input
        .route(&mut context, mouse(PointerPhase::Up, (3.0, grab.1)))
        .unwrap();
    relayout(&mut context);
    assert_eq!(frame_box(&context, "left").width, 40.0, "the minimum");
    take();

    // a corner dragged down into its own area splits it top and bottom, with a preview
    let (_, _, _, corners) = area(&context, "right");
    let corner = center(
        nana_ui_runtime::__framework::world_component_layout_box(context.world(), corners[0])
            .unwrap(),
    );
    input
        .route(&mut context, mouse(PointerPhase::Down, corner))
        .unwrap();
    input
        .route(
            &mut context,
            mouse(PointerPhase::Move, (corner.0 + 4.0, 200.0)),
        )
        .unwrap();
    relayout(&mut context);
    let preview = nana_ui_runtime::__framework::world_component_layout_box(
        context.world(),
        parts(&context).preview,
    )
    .unwrap();
    assert_eq!(preview.height, 2.0, "the cut line");
    assert!((preview.y - 199.0).abs() < 1.0, "{preview:?}");
    input
        .route(
            &mut context,
            mouse(PointerPhase::Up, (corner.0 + 4.0, 200.0)),
        )
        .unwrap();
    assert_eq!(
        take(),
        [AreaChange::Split {
            area: "right".into(),
            new: "area-1".into()
        }]
    );
    relayout(&mut context);
    let top = frame_box(&context, "right");
    let bottom = frame_box(&context, "area-1");
    assert!((top.height - 199.0).abs() < 1.5, "{top:?}");
    assert_eq!(bottom.y, top.y + top.height + 2.0);
    assert_eq!(
        context.world().parent_id(keyed(&context, "right")),
        Some(area(&context, "right").2),
        "the content moved into the new tree"
    );

    // a corner dragged into a non-sibling does nothing; into its sibling joins
    let (_, _, _, corners) = area(&context, "left");
    let corner = center(
        nana_ui_runtime::__framework::world_component_layout_box(context.world(), corners[1])
            .unwrap(),
    );
    input
        .route(&mut context, mouse(PointerPhase::Down, corner))
        .unwrap();
    input
        .route(&mut context, mouse(PointerPhase::Move, center(bottom)))
        .unwrap();
    input
        .route(&mut context, mouse(PointerPhase::Up, center(bottom)))
        .unwrap();
    assert!(take().is_empty());
    let (_, _, _, corners) = area(&context, "right");
    let corner = center(
        nana_ui_runtime::__framework::world_component_layout_box(context.world(), corners[0])
            .unwrap(),
    );
    input
        .route(&mut context, mouse(PointerPhase::Down, corner))
        .unwrap();
    input
        .route(&mut context, mouse(PointerPhase::Move, center(bottom)))
        .unwrap();
    relayout(&mut context);
    let preview = nana_ui_runtime::__framework::world_component_layout_box(
        context.world(),
        parts(&context).preview,
    )
    .unwrap();
    assert_eq!(preview, bottom, "the area that goes is shaded");
    input
        .route(&mut context, mouse(PointerPhase::Up, center(bottom)))
        .unwrap();
    assert_eq!(
        take(),
        [AreaChange::Joined {
            kept: "right".into(),
            removed: "area-1".into()
        }]
    );
    relayout(&mut context);
    assert_eq!(context.read(layout, |l| l.model.leaves().len()).unwrap(), 2);

    // maximize shows one area over the whole layout, and restores
    AreaLayout::toggle_maximized(&mut context, layout, Some("right")).unwrap();
    relayout(&mut context);
    assert_eq!(frame_box(&context, "right").width, 402.0);
    let hidden = context
        .read(
            Entity::<crate::area_layout::AreaBox>::from_stable_id(area(&context, "left").0),
            |frame| frame.style.layout.display,
        )
        .unwrap();
    assert_eq!(hidden, Some(nana_ui_core::DisplaySpec::None));
    AreaLayout::toggle_maximized(&mut context, layout, Some("right")).unwrap();
    relayout(&mut context);
    assert_eq!(frame_box(&context, "left").width, 40.0);
    assert_eq!(
        take(),
        [
            AreaChange::Maximized(Some("right".into())),
            AreaChange::Maximized(None)
        ]
    );

    // another layout (a workspace) moves the contents; they keep their nodes
    let outliner = keyed(&context, "left");
    AreaLayout::set_layout(
        &mut context,
        layout,
        AreaLayoutModel::single("area-9", "notes"),
    )
    .unwrap();
    relayout(&mut context);
    assert_eq!(
        context.world().parent_id(notes),
        Some(area(&context, "area-9").2)
    );
    assert_eq!(
        context.world().parent_id(outliner),
        Some(parts(&context).stash)
    );
    let saved = context.read(layout, |l| l.model.clone()).unwrap();
    assert_eq!(saved.leaves(), ["area-9"]);
    let mut back = AreaLayoutModel::single("left", "outliner");
    back.split("left", AreaAxis::Horizontal, 0.5, "right");
    AreaLayout::set_layout(&mut context, layout, back).unwrap();
    relayout(&mut context);
    assert_eq!(
        keyed(&context, "left"),
        outliner,
        "the same node, its state kept"
    );
    assert_eq!(
        context.world().parent_id(outliner),
        Some(area(&context, "left").2)
    );
}

#[test]
#[cfg(feature = "area-layout")]
fn area_layout_capabilities_gate_hotzones_dividers_cursors_preview_and_actions() {
    use nana_ui_input::{InputPayload, PointerInput, PointerPhase};

    static HEARD: Mutex<Vec<AreaChange>> = Mutex::new(Vec::new());
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let root = context
        .create_component(document, nana_ui_runtime::Stack::fill_column(0.0))
        .unwrap();
    let mut model = AreaLayoutModel::single("left", "outliner");
    assert!(model.split("left", AreaAxis::Horizontal, 0.25, "right"));
    context
        .mount_view(root.stable_id(), move || {
            widget(
                AreaLayout::new(model.clone())
                    .min_size(40.0)
                    .capabilities(AreaCapabilities::none()),
            )
            .on(|e: &AreaLayoutChanged| HEARD.lock().unwrap().push(e.change.clone()))
            .children((
                widget(nana_ui_runtime::Text::new("outliner")).key("left"),
                widget(nana_ui_runtime::Text::new("viewport")).key("right"),
            ))
        })
        .unwrap();
    let layout = Entity::<AreaLayout>::from_stable_id(
        context.world().node(root.stable_id()).unwrap().children[0],
    );
    let relayout = |context: &mut AppContext| {
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(402.0, 300.0))
            .unwrap();
        context.rebuild_hit_test(document);
    };
    relayout(&mut context);
    HEARD.lock().unwrap().clear();

    let parts = nana_ui_runtime::__framework::cx_assembled_slot::<crate::area_layout::AreaParts>(
        &context,
        layout.stable_id(),
    )
    .cloned()
    .unwrap();
    let bar = parts
        .nodes
        .iter()
        .find_map(|p| match p {
            crate::area_layout::AreaPart::Split { bar, .. } => Some(*bar),
            _ => None,
        })
        .unwrap();
    let left_corners = parts
        .nodes
        .iter()
        .find_map(|p| match p {
            crate::area_layout::AreaPart::Area { id, corners, .. } if id == "left" => {
                Some(*corners)
            }
            _ => None,
        })
        .unwrap();

    // Corners are hidden & non-interactive; divider has no resize cursor & non-interactive.
    for corner in left_corners {
        let style = context.world().node_style(corner).unwrap();
        assert_eq!(style.layout.display, Some(nana_ui_core::DisplaySpec::None));
        assert_eq!(style.layout.cursor, None);
        assert!(!context.world().interaction(corner).unwrap().pointer_events);
    }
    let bar_style = context.world().node_style(bar).unwrap();
    assert_eq!(bar_style.layout.cursor, None);
    assert!(!context.world().interaction(bar).unwrap().pointer_events);

    // Pointer drags on divider & corner are ignored; no preview, no ratio change, no events.
    let mut input = nana_ui_runtime::HeadlessInput::bind(&mut context, document);
    let mouse = |phase, (x, y): (f32, f32)| InputPayload::Pointer(PointerInput::mouse(phase, x, y));
    let bar_box =
        nana_ui_runtime::__framework::world_component_layout_box(context.world(), bar).unwrap();
    let bar_center = (
        bar_box.x + bar_box.width / 2.0,
        bar_box.y + bar_box.height / 2.0,
    );
    input
        .route(&mut context, mouse(PointerPhase::Down, bar_center))
        .unwrap();
    input
        .route(
            &mut context,
            mouse(PointerPhase::Move, (220.0, bar_center.1)),
        )
        .unwrap();
    input
        .route(&mut context, mouse(PointerPhase::Up, (220.0, bar_center.1)))
        .unwrap();
    input
        .route(&mut context, mouse(PointerPhase::Down, (4.0, 4.0)))
        .unwrap();
    input
        .route(&mut context, mouse(PointerPhase::Move, (40.0, 40.0)))
        .unwrap();
    relayout(&mut context);
    assert_eq!(
        context
            .world()
            .node_style(parts.preview)
            .unwrap()
            .layout
            .display,
        Some(nana_ui_core::DisplaySpec::None)
    );
    input
        .route(&mut context, mouse(PointerPhase::Up, (40.0, 40.0)))
        .unwrap();

    // Programmatic actions are also gated by capabilities.
    assert_eq!(
        AreaLayout::split_area(&mut context, layout, "right", AreaAxis::Vertical, 0.5).unwrap(),
        None
    );
    assert!(!AreaLayout::join_areas(&mut context, layout, "left", "right").unwrap());
    AreaLayout::toggle_maximized(&mut context, layout, Some("right")).unwrap();
    assert_eq!(
        context.read(layout, |l| l.model.maximized.clone()).unwrap(),
        None
    );
    assert_eq!(context.read(layout, |l| l.model.leaves().len()).unwrap(), 2);
    assert!(HEARD.lock().unwrap().is_empty());

    // Enable join only: corner activates, split stays blocked, join into sibling succeeds!
    AreaLayout::set_capabilities(&mut context, layout, AreaCapabilities::none().join(true))
        .unwrap();
    relayout(&mut context);
    assert!(
        context
            .world()
            .interaction(left_corners[0])
            .unwrap()
            .pointer_events
    );
    assert_eq!(
        AreaLayout::split_area(&mut context, layout, "left", AreaAxis::Vertical, 0.5).unwrap(),
        None
    );
    assert!(AreaLayout::join_areas(&mut context, layout, "left", "right").unwrap());
    assert_eq!(
        *HEARD.lock().unwrap(),
        vec![AreaChange::Joined {
            kept: "left".into(),
            removed: "right".into()
        }]
    );
}

#[test]
#[cfg(feature = "area-layout")]
fn area_layout_collapse_updates_geometry_preserves_ratio_and_hides_content_from_hit_test_and_tab() {
    use nana_ui_input::{InputPayload, KeyInput, KeyState};

    static HEARD: Mutex<Vec<AreaChange>> = Mutex::new(Vec::new());
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let root = context
        .create_component(document, nana_ui_runtime::Stack::fill_column(0.0))
        .unwrap();
    // Horizontal(Vertical(outliner, layers), viewport)
    let mut model = AreaLayoutModel::single("outliner", "outliner");
    assert!(model.split("outliner", AreaAxis::Horizontal, 0.25, "viewport"));
    model.set_editor("viewport", "viewport");
    assert!(model.split("outliner", AreaAxis::Vertical, 0.5, "layers"));
    model.set_editor("layers", "layers");

    let chrome = AreaChrome {
        frame_radius: RadiusTier::Sm,
        header_background: SemanticColorRole::Header,
        header_divider: true,
        header_height: Some(28.0),
        collapsed_width: Some(32.0),
    };
    context
        .mount_view(root.stable_id(), move || {
            widget(AreaLayout::new(model.clone()).gap(2.0).chrome(chrome))
                .on(|e: &AreaLayoutChanged| HEARD.lock().unwrap().push(e.change.clone()))
                .children((
                    widget(Button::new("OutlinerHdr")).key("outliner:header"),
                    widget(Button::new("OutlinerBtn")).key("outliner"),
                    widget(Button::new("LayersBtn")).key("layers"),
                    widget(Button::new("VpBtn")).key("viewport"),
                ))
        })
        .unwrap();
    let layout = Entity::<AreaLayout>::from_stable_id(
        context.world().node(root.stable_id()).unwrap().children[0],
    );
    let relayout = |context: &mut AppContext| {
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(802.0, 602.0))
            .unwrap();
        context.rebuild_hit_test(document);
    };
    relayout(&mut context);
    HEARD.lock().unwrap().clear();

    let keyed = |context: &AppContext, key: &str| {
        context
            .assembled_child(layout.stable_id(), key)
            .expect("keyed child")
    };
    let area_frame = |context: &AppContext, id: &str| {
        nana_ui_runtime::__framework::cx_assembled_slot::<crate::area_layout::AreaParts>(
            context,
            layout.stable_id(),
        )
        .unwrap()
        .nodes
        .iter()
        .find_map(|p| match p {
            crate::area_layout::AreaPart::Area { id: a, frame, .. } if a == id => Some(*frame),
            _ => None,
        })
        .unwrap()
    };
    let box_of = |context: &AppContext, id| {
        nana_ui_runtime::__framework::world_component_layout_box(context.world(), id).unwrap()
    };

    let expanded_outliner = box_of(&context, area_frame(&context, "outliner"));
    let expanded_vp = box_of(&context, area_frame(&context, "viewport"));
    assert_eq!(expanded_outliner.width, 200.0);
    assert_eq!(expanded_outliner.height, 300.0);
    assert_eq!(expanded_vp.width, 600.0);

    let outliner_btn = keyed(&context, "outliner");
    let outliner_hdr_btn = keyed(&context, "outliner:header");
    let layers_btn = keyed(&context, "layers");
    let vp_btn = keyed(&context, "viewport");

    // Collapse "outliner" vertically -> 28px header height, layers gets remaining height; ratio kept.
    assert!(AreaLayout::set_collapsed(&mut context, layout, "outliner", true).unwrap());
    assert!(!AreaLayout::set_collapsed(&mut context, layout, "outliner", true).unwrap());
    relayout(&mut context);
    assert_eq!(
        *HEARD.lock().unwrap(),
        vec![AreaChange::Collapsed {
            area: "outliner".into(),
            collapsed: true
        }]
    );
    let collapsed_outliner = box_of(&context, area_frame(&context, "outliner"));
    let stretched_layers = box_of(&context, area_frame(&context, "layers"));
    assert_eq!(collapsed_outliner.height, 28.0);
    assert_eq!(collapsed_outliner.width, 200.0);
    assert_eq!(stretched_layers.height, 572.0);

    // Collapsed leaf content is omitted from hit-test, accessibility, and Tab focus traversal!
    let outliner_btn_box = box_of(&context, outliner_btn);
    let hit =
        context
            .world()
            .hit_test(document, outliner_btn_box.x + 2.0, outliner_btn_box.y + 2.0);
    assert_ne!(hit, Some(outliner_btn));
    let a11y_ids: Vec<_> = context
        .world()
        .project_accessibility(document)
        .into_iter()
        .map(|n| n.id)
        .collect();
    assert!(!a11y_ids.contains(&outliner_btn));
    assert!(a11y_ids.contains(&outliner_hdr_btn));

    context.focus_node(document, outliner_hdr_btn).unwrap();
    let mut input = nana_ui_runtime::HeadlessInput::bind(&mut context, document);
    for state in [KeyState::Pressed, KeyState::Released] {
        input
            .route(
                &mut context,
                InputPayload::Key(KeyInput::named("Tab", "Tab", state, Default::default())),
            )
            .unwrap();
    }
    assert_ne!(context.world().focused(document), Some(outliner_btn));
    assert_eq!(context.world().focused(document), Some(layers_btn));

    // Collapse "layers" too -> whole left column subtree propagates collapse to Horizontal split (32px)!
    assert!(AreaLayout::set_collapsed(&mut context, layout, "layers", true).unwrap());
    relayout(&mut context);
    assert_eq!(
        box_of(&context, area_frame(&context, "outliner")).width,
        32.0
    );
    assert_eq!(box_of(&context, area_frame(&context, "layers")).width, 32.0);
    assert_eq!(
        box_of(&context, area_frame(&context, "viewport")).width,
        768.0
    );

    // Maximizing a collapsed area shows its content cleanly, and un-maximizing restores collapsed state.
    AreaLayout::toggle_maximized(&mut context, layout, Some("outliner")).unwrap();
    relayout(&mut context);
    assert_eq!(
        box_of(&context, area_frame(&context, "outliner")).width,
        802.0
    );
    assert!(
        !context
            .world()
            .node_style(context.world().parent_id(outliner_btn).unwrap())
            .unwrap()
            .layout
            .omits_box()
    );
    assert_eq!(
        context
            .world()
            .hit_test(document, outliner_btn_box.x + 2.0, outliner_btn_box.y + 2.0),
        Some(outliner_btn)
    );
    AreaLayout::toggle_maximized(&mut context, layout, None).unwrap();
    relayout(&mut context);
    assert_eq!(
        box_of(&context, area_frame(&context, "outliner")).width,
        32.0
    );
    assert!(
        context
            .world()
            .node_style(context.world().parent_id(outliner_btn).unwrap())
            .unwrap()
            .layout
            .omits_box()
    );

    // Expand both back -> exact original geometry restored!
    assert!(AreaLayout::set_collapsed(&mut context, layout, "outliner", false).unwrap());
    assert!(AreaLayout::set_collapsed(&mut context, layout, "layers", false).unwrap());
    relayout(&mut context);
    assert_eq!(
        box_of(&context, area_frame(&context, "outliner")),
        expanded_outliner
    );
    assert_eq!(
        box_of(&context, area_frame(&context, "viewport")),
        expanded_vp
    );
    let hit_after =
        context
            .world()
            .hit_test(document, outliner_btn_box.x + 2.0, outliner_btn_box.y + 2.0);
    assert_eq!(hit_after, Some(outliner_btn));
    assert!(vp_btn != outliner_btn);
}
