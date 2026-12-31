use std::sync::Arc;

use nana_ui_devtools::agent::RuntimeAgentSession;
use nana_ui_devtools::offscreen::{self, Size};
use nana_ui_headless::RuntimeDocument;
use nana_ui_runtime::{DocumentId, LengthSpec, Stack, ThemeAppearance};
use nana_ui_scene::ScenePrimitiveKind;
use nana_ui_widgets::{DiffHunk, DiffLayout, DiffLine, DiffReviewActions, DiffView};

fn export_stage0_png(name: &str, size: Size<u32>, pixels: &[u8]) {
    let Some(dir) = std::env::var_os("NANA_STAGE0_SNAPSHOT_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    offscreen::write_painter_png(&dir.join(name), size, pixels).unwrap();
}

#[test]
fn diff_view_hunk_only_reject_label_renders_unified_and_split() {
    if !offscreen::pixels_available() {
        return;
    }

    let hunks: Arc<[DiffHunk]> = Arc::from([
        DiffHunk::new(
            "@@ -1,2 +1,2 @@",
            vec![
                DiffLine::removed(
                    1,
                    "    let very_long_left_side_identifier = calculate_something_very_long_here(alpha, beta, gamma);",
                ),
                DiffLine::added(1, "    let x = 2;"),
            ],
        ),
        DiffHunk::new(
            "@@ -10,1 +10,1 @@",
            vec![DiffLine::added(10, "    let second_hunk = true;")],
        ),
    ]);

    for (layout, filename) in [
        (DiffLayout::Unified, "diff_view_unified.png"),
        (DiffLayout::Split, "diff_view_split.png"),
    ] {
        let id = DocumentId::new(1).unwrap();
        let mut doc = RuntimeDocument::new(id);
        {
            let cx = doc.context_mut();
            cx.set_reduced_motion(true);
            let root = cx
                .create_component(
                    id,
                    Stack::column(0.0)
                        .padding(12.0)
                        .width(LengthSpec::Px(520.0))
                        .height(LengthSpec::Px(260.0)),
                )
                .unwrap();
            let diff = cx
                .create_detached_component(
                    id,
                    DiffView::new(Arc::clone(&hunks))
                        .layout(layout)
                        .review_actions(DiffReviewActions::HunkOnly)
                        .allow_accept(false)
                        .allow_reject(true)
                        .reject_label("Discard"),
                )
                .unwrap();
            cx.append_child(root, diff).unwrap();
            assert!(DiffView::assemble(cx, diff).unwrap());
        }

        let mut session = RuntimeAgentSession::new(doc, 520, 260).unwrap();
        let (size, pixels) = session.screenshot_rgba().unwrap();
        export_stage0_png(filename, size, &pixels);

        let texts: Vec<&str> = session
            .document()
            .scene()
            .primitives()
            .filter_map(|p| match &p.kind {
                ScenePrimitiveKind::Text { content, .. } => Some(content.as_str()),
                _ => None,
            })
            .collect();
        let discard_count = texts.iter().filter(|text| **text == "Discard").count();
        assert_eq!(
            discard_count, 2,
            "{layout:?}: expected custom reject_label `Discard` on both hunks, got {texts:?}"
        );
        for omitted in ["接受块0", "拒绝块0", "接受行0.0", "拒绝行0.0"] {
            assert!(
                !texts.contains(&omitted),
                "{layout:?}: omitted action `{omitted}` must not render"
            );
        }

        let background = &pixels[..4];
        assert!(
            pixels.chunks_exact(4).any(|px| px != background),
            "{layout:?}: DiffView must paint non-background pixels"
        );
    }
}

/// WCAG contrast of two opaque pixels.
fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let luminance = |pixel: [u8; 3]| {
        let [r, g, b] = pixel.map(|channel| {
            let channel = f32::from(channel) / 255.0;
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn line_actions_read_on_the_tint_of_their_line() {
    if !offscreen::pixels_available() {
        return;
    }
    let hunks: Arc<[DiffHunk]> = Arc::from([DiffHunk::new(
        "@@ -1,3 +1,3 @@",
        vec![
            DiffLine::context(1, 1, "fn save(task: &Task) {"),
            DiffLine::removed(2, "    db.write(task);"),
            DiffLine::added(2, "    entry.save(task)?;"),
            DiffLine::context(3, 3, "}"),
        ],
    )]);
    for (theme, filename) in [
        (ThemeAppearance::Light, "diff_view_line_actions_light.png"),
        (ThemeAppearance::Dark, "diff_view_line_actions_dark.png"),
    ] {
        let id = DocumentId::new(1).unwrap();
        let mut doc = RuntimeDocument::new(id);
        let cx = doc.context_mut();
        cx.set_reduced_motion(true);
        cx.set_preset_theme(theme).unwrap();
        let root = cx
            .create_component(
                id,
                Stack::column(0.0)
                    .padding(12.0)
                    .width(LengthSpec::Px(520.0))
                    .height(LengthSpec::Px(220.0)),
            )
            .unwrap();
        let diff = cx
            .create_detached_component(
                id,
                DiffView::new(Arc::clone(&hunks))
                    .allow_reject(false)
                    .accept_label("Note"),
            )
            .unwrap();
        cx.append_child(root, diff).unwrap();
        assert!(DiffView::assemble(cx, diff).unwrap());

        let mut session = RuntimeAgentSession::new(doc, 520, 220).unwrap();
        let (size, pixels) = session.screenshot_rgba().unwrap();
        export_stage0_png(filename, size, &pixels);

        let pixel = |x: f32, y: f32| {
            let at = (y as usize * size.width as usize + x as usize) * 4;
            [pixels[at], pixels[at + 1], pixels[at + 2]]
        };
        let world = session.document().context().world();
        let actions: Vec<_> = world
            .project_accessibility(id)
            .into_iter()
            .filter(|node| node.label.as_deref() == Some("Note"))
            .filter_map(|node| world.node_viewport_bounds(node.id))
            .collect();
        assert_eq!(actions.len(), 3, "the hunk's and one for each changed line");
        for action in &actions[1..] {
            let middle = action.y + action.height / 2.0;
            let line = pixel(action.x - 3.0, middle);
            let fill = pixel(action.x + 4.0, middle);
            assert_ne!(fill, line, "{theme:?}: the action has a fill of its own");
            let ink = (action.x as usize + 4..action.right() as usize - 4)
                .flat_map(|x| {
                    (action.y as usize + 4..action.bottom() as usize - 4).map(move |y| (x, y))
                })
                .map(|(x, y)| contrast(pixel(x as f32, y as f32), fill))
                .fold(0.0, f32::max);
            assert!(ink >= 4.5, "{theme:?}: its label stands out by {ink}");
        }
    }
}
