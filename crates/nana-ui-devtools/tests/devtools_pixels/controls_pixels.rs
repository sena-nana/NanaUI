use std::sync::Arc;

use nana_ui_core::{HAIRLINE, SemanticColorRole};
use nana_ui_devtools::agent::RuntimeAgentSession;
use nana_ui_devtools::offscreen::{self, Size};
use nana_ui_headless::RuntimeDocument;
use nana_ui_runtime::scene_contract::{TEXT_LINE_LABELS_NS, widget_collection_slot};
use nana_ui_runtime::view::{
    IntoView, button, column, icon_button, list_item, node_ref, search_input, signal, text, widget,
};
use nana_ui_runtime::{DocumentId, Icons, LengthSpec, RowToolsRest, Stack, TextArea};
use nana_ui_scene::{PrimitiveId, ScenePrimitiveKind};
use nana_ui_shell::SidebarRow;
use nana_ui_shell::view::SidebarRowSlotsElExt;

fn export_stage0_png(name: &str, size: Size<u32>, pixels: &[u8]) {
    let Some(dir) = std::env::var_os("NANA_STAGE0_SNAPSHOT_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    offscreen::write_painter_png(&dir.join(name), size, pixels).unwrap();
}

#[test]
fn search_input_paints_single_outer_border_focused_and_unfocused() {
    if !offscreen::pixels_available() {
        return;
    }

    let id = DocumentId::new(1).unwrap();
    let mut doc = RuntimeDocument::new(id);
    let query = signal(String::new());
    let input_ref = node_ref();
    let outside_ref = node_ref();
    {
        let cx = doc.context_mut();
        cx.set_reduced_motion(true);
        cx.mount_view_root(id, move || {
            column()
                .padding(12.0)
                .gap(8.0)
                .width(LengthSpec::Px(280.0))
                .children((
                    search_input(query)
                        .placeholder("Search...")
                        .node_ref(input_ref)
                        .into_any(),
                    button("Outside").node_ref(outside_ref).into_any(),
                ))
        })
        .unwrap();
    }

    let mut session = RuntimeAgentSession::new(doc, 300, 110).unwrap();
    let inner = input_ref.get_untracked().expect("inner TextInput id");
    let outer = session
        .document()
        .context()
        .world()
        .parent_id(inner)
        .expect("outer Stack id");

    let assert_single_border = |session: &RuntimeAgentSession,
                                expected_border: SemanticColorRole| {
        let world = session.document().context().world();
        let outer_style = world.node_style(outer).unwrap();
        assert_eq!(outer_style.border_role(), Some(expected_border));
        assert_eq!(outer_style.layout.border_width, Some(HAIRLINE));

        let inner_style = world.node_style(inner).unwrap();
        assert_eq!(inner_style.border_role(), None);
        assert_eq!(inner_style.background_role(), None);
        assert_eq!(inner_style.layout.border_width, Some(0.0));

        let scene = session.document().scene();
        let outer_bordered_quads = scene
            .primitives()
            .filter(|p| {
                p.id.node == outer
                    && matches!(
                        &p.kind,
                        ScenePrimitiveKind::Quad {
                            border_color: Some(_),
                            border_width,
                            ..
                        } if *border_width > 0.0
                    )
            })
            .count();
        assert_eq!(
            outer_bordered_quads, 1,
            "outer search_input frame must emit exactly one border primitive"
        );
        let inner_bordered_quads = scene
            .primitives()
            .filter(|p| {
                p.id.node == inner
                    && matches!(
                        &p.kind,
                        ScenePrimitiveKind::Quad {
                            border_color: Some(_),
                            border_width,
                            ..
                        } if *border_width > 0.0
                    )
            })
            .count();
        assert_eq!(
            inner_bordered_quads, 0,
            "inner TextInput must not emit a second border primitive"
        );
    };

    assert_single_border(&session, SemanticColorRole::Border);
    let (size, unfocused) = session.screenshot_rgba().unwrap();
    export_stage0_png("search_input_unfocused.png", size, &unfocused);

    assert!(
        session
            .document_mut()
            .context_mut()
            .focus_node(id, inner)
            .unwrap()
    );
    session.flush().unwrap();
    session
        .document_mut()
        .context_mut()
        .advance_animations(std::time::Duration::from_secs(1));

    assert_single_border(&session, SemanticColorRole::BorderStrong);
    let (_, focused) = session.screenshot_rgba().unwrap();
    export_stage0_png("search_input_focused.png", size, &focused);
    assert_ne!(
        unfocused, focused,
        "focusing search_input must visibly update the outer border"
    );
}

#[test]
fn textarea_line_numbers_renders_xl_gutter_gap() {
    if !offscreen::pixels_available() {
        return;
    }

    let id = DocumentId::new(1).unwrap();
    let mut doc = RuntimeDocument::new(id);
    let area = {
        let cx = doc.context_mut();
        cx.set_reduced_motion(true);
        let root = cx
            .create_component(
                id,
                Stack::column(0.0)
                    .padding(12.0)
                    .width(LengthSpec::Px(320.0))
                    .height(LengthSpec::Px(160.0)),
            )
            .unwrap();
        let mut ta = TextArea::new("fn main() {\n    let value = 42;\n}\n").line_numbers(true);
        let layout = Arc::make_mut(&mut ta.style.layout);
        layout.width = Some(LengthSpec::Fill);
        layout.height = Some(LengthSpec::Fill);
        let area = cx.create_detached_component(id, ta).unwrap();
        cx.append_child(root, area).unwrap();
        area
    };

    let mut session = RuntimeAgentSession::new(doc, 320, 160).unwrap();
    let (size, pixels) = session.screenshot_rgba().unwrap();
    export_stage0_png("textarea_line_numbers.png", size, &pixels);

    let world = session.document().context().world();
    let area_box = world.layout_box(area.stable_id()).expect("TextArea box");
    let geometry = world
        .text_input_geometry(area.stable_id())
        .expect("TextArea geometry");
    let label_bounds = session
        .document()
        .scene()
        .primitive(PrimitiveId {
            node: area.stable_id(),
            slot: widget_collection_slot(TEXT_LINE_LABELS_NS, 0),
        })
        .expect("line 1 label primitive")
        .bounds;

    let label_x = area_box.x + label_bounds.x;
    let label_y = area_box.y + label_bounds.y;
    let label_right = label_x + label_bounds.width;
    let separation = geometry.text.bounds.x - label_right;
    assert!(
        (separation - nana_ui_core::space::XL).abs() < 0.01,
        "expected SpacingStep::Xl ({}) gutter gap, got {separation}",
        nana_ui_core::space::XL
    );

    let stride = size.width as usize;
    let px = |x: u32, y: u32| -> [u8; 4] {
        let i = (y as usize * stride + x as usize) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };

    let gap_x0 = (label_right + 1.5).ceil() as u32;
    let gap_x1 = (geometry.text.bounds.x - 1.5).floor() as u32;
    assert!(
        gap_x1 > gap_x0,
        "gutter gap must span multiple physical pixels ({gap_x0}..{gap_x1})"
    );
    let y0 = label_y.ceil() as u32;
    let y1 = (label_y + label_bounds.height).floor() as u32;
    let surface_px = px(gap_x0, y0);
    for y in y0..y1 {
        for x in gap_x0..=gap_x1 {
            assert_eq!(
                px(x, y),
                surface_px,
                "gutter gap at ({x},{y}) must stay clear of glyph ink"
            );
        }
    }

    let has_ink = |x_start: f32, x_end: f32| -> bool {
        let xs = x_start.floor() as u32..=(x_end.ceil() as u32).min(size.width - 1);
        (y0..=y1).any(|y| xs.clone().any(|x| px(x, y) != surface_px))
    };
    assert!(
        has_ink(label_x, label_right),
        "line number label must paint visible glyphs"
    );
    assert!(
        has_ink(geometry.text.bounds.x, geometry.text.bounds.x + 24.0),
        "column-0 text must paint visible glyphs"
    );
}

#[test]
fn list_item_leading_text_and_sidebar_row_yield_tools_render_cleanly() {
    if !offscreen::pixels_available() {
        return;
    }

    let id = DocumentId::new(1).unwrap();
    let mut doc = RuntimeDocument::new(id);
    let tool_ref = node_ref();
    let row_ref = node_ref();
    {
        let cx = doc.context_mut();
        cx.set_reduced_motion(true);
        cx.mount_view_root(id, move || {
            column()
                .padding(12.0)
                .gap(8.0)
                .width(LengthSpec::Px(300.0))
                .children((
                    list_item("src/main.rs").leading(text("M")),
                    widget(SidebarRow::new("Shader").tools_rest(RowToolsRest::Yield))
                        .node_ref(row_ref)
                        .tools(icon_button(Icons::Close, "Pin").node_ref(tool_ref)),
                ))
        })
        .unwrap();
    }

    let mut session = RuntimeAgentSession::new(doc, 320, 110).unwrap();
    let (size, pixels) = session.screenshot_rgba().unwrap();
    export_stage0_png("list_item_leading_and_sidebar_row.png", size, &pixels);

    let world = session.document().context().world();
    let row_id = row_ref.get_untracked().expect("SidebarRow id");
    let tool_id = tool_ref.get_untracked().expect("yielded tool id");
    assert!(
        world.node_style(tool_id).unwrap().layout.hidden,
        "RowToolsRest::Yield must hide tools at rest"
    );
    assert_eq!(
        world.text(row_id),
        Some("Shader"),
        "SidebarRow label must be preserved when yielded tools are hidden"
    );

    let texts: Vec<&str> = session
        .document()
        .scene()
        .primitives()
        .filter_map(|p| match &p.kind {
            ScenePrimitiveKind::Text { content, .. } => Some(content.as_str()),
            _ => None,
        })
        .collect();
    for expected in ["M", "src/main.rs", "Shader"] {
        assert!(
            texts.contains(&expected),
            "expected text `{expected}` in scene, got {texts:?}"
        );
    }

    let background = &pixels[..4];
    assert!(
        pixels.chunks_exact(4).any(|px| px != background),
        "rendered snapshot must contain non-background glyph pixels"
    );
}
