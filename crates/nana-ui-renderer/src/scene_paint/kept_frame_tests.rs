//! What a painter keeps of its last frame draws what a painter that kept
//! nothing draws, over changes nobody chose: marks the scene names, buckets
//! built again in place, and the commands of the frame before.
use super::tests::{colored_quad_node, overflowing_text_child, paint_scene_rgba, test_device};
use super::*;
use nana_ui_runtime::scene_contract::{
    VisualRole, WidgetGlyph, WidgetIcon, WidgetPaintOp, WidgetPaintOutput,
};
use nana_ui_runtime::{LayoutBox, StableNodeId, TextContent};
use nana_ui_scene::UiScene;
use nana_ui_scene_ir::ExtractedNode;
use std::sync::Arc;

const SIDE: u32 = 128;
const CELLS: u64 = 64;

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }
}

fn color(dice: &mut Dice) -> [f32; 4] {
    let mut part = || 0.2 * dice.roll(6) as f32;
    [
        part(),
        part(),
        part(),
        [1.0, 1.0, 0.5][dice.roll(3) as usize],
    ]
}

/// One of the cells of the page: a box, an icon or, in the lower half, a
/// word. `dice` says what it is like and `paint` in which colors.
fn cell(at: u64, mut dice: Dice, paint: &mut Dice) -> ExtractedNode {
    let dice = &mut dice;
    let (x, y) = ((at % 8) as f32 * 16.0, (at / 8) as f32 * 16.0);
    let id = at + 2;
    let mut node = match at % 5 {
        3 if at >= CELLS / 2 => {
            let mut node = overflowing_text_child(id, 1, x, y, 16.0, 16.0, color(paint));
            node.text = Some(TextContent {
                value: ["a", "bc", "Q"][dice.roll(3) as usize].into(),
            });
            node
        }
        kind => {
            // Over the cells beside it, whose draws may not pass it then.
            let grown = dice.roll(3) as f32 * 14.0;
            let mut node = colored_quad_node(id, x, y, 8.0 + grown, 12.0 + grown, color(paint));
            if kind == 4 {
                let mut output = WidgetPaintOutput {
                    role: VisualRole::REPLACES_FLOW_CONTENT,
                    ..WidgetPaintOutput::with_node_text()
                };
                for icon in 0..dice.roll(3) {
                    output.push(
                        3,
                        WidgetPaintOp::Icon(WidgetIcon {
                            bounds: LayoutBox {
                                x: icon as f32 * 6.0,
                                y: 0.0,
                                width: 10.0,
                                height: 10.0,
                            },
                            glyph: WidgetGlyph::Icon(
                                [crate::Icons::Search, crate::Icons::Close][dice.roll(2) as usize],
                            ),
                            color: Some(color(paint).into()),
                            align_to_adjacent_text: false,
                        }),
                    );
                }
                node.widget_paint = Some(Arc::new(output));
            }
            node
        }
    };
    if dice.roll(8) == 0 {
        Arc::make_mut(&mut node.source_style.layout).opacity = Some(0.5);
    }
    node.parent = StableNodeId::new(1);
    node
}

#[test]
fn a_frame_drawn_from_what_was_kept_is_the_frame_drawn_from_nothing() {
    let (device, queue) = test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut kept_batches = 0;
    let paint = |painter: &mut SceneWgpuPainter, scene: &UiScene| {
        let side = SIDE as f32;
        paint_scene_rgba(&device, &queue, painter, scene, [side; 2], [SIDE; 2], 1.0)
    };
    // The last draws one box over another only once it has grown.
    for seed in [1, 2, 3, 4, 5, 37u64] {
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let side = SIDE as f32;
        let mut root = colored_quad_node(1, 0.0, 0.0, side, side, [0.05, 0.06, 0.08, 1.0]);
        let mut shapes: Vec<u64> = (0..CELLS).map(|_| 1 + dice.roll(1 << 40)).collect();
        let cells: Vec<_> = (0..CELLS)
            .map(|at| cell(at, Dice(shapes[at as usize]), &mut dice))
            .collect();
        root.children = Arc::new(cells.iter().map(|cell| cell.id).collect());
        let mut scene = UiScene::new();
        scene.apply_delta(std::iter::once(root).chain(cells), []);
        let mut painter = SceneWgpuPainter::for_test(format);
        for frame in 0..40 {
            let kept = paint(&mut painter, &scene);
            let mut fresh = SceneWgpuPainter::for_test(format);
            assert!(
                kept == paint(&mut fresh, &scene),
                "seed {seed}, frame {frame}: what was kept draws otherwise"
            );
            // Mostly one cell at a time, as a pointer does, over and over.
            for _ in 0..=dice.roll(12) / 10 {
                let at = dice.roll(CELLS);
                let shape = &mut shapes[at as usize];
                if dice.roll(3) == 0 {
                    *shape = 1 + dice.roll(1 << 40);
                }
                scene.apply_delta([cell(at, Dice(*shape), &mut dice)], []);
            }
        }
        kept_batches += painter
            .default_target()
            .and_then(|target| target.cache.span_cache.as_ref())
            .map_or(0, |cache| cache.kept_batches);
    }
    assert!(
        kept_batches > 20,
        "the commands were kept {kept_batches} times"
    );
}

#[test]
fn a_change_of_one_cell_records_the_draws_that_reach_it() {
    let (device, queue) = test_device();
    let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
    let side = 256.0;
    let mut root = colored_quad_node(1, 0.0, 0.0, side, side, [0.05, 0.06, 0.08, 1.0]);
    // A box over half of the one before it cannot be drawn together with
    // the icon that lies between them.
    let mut dice = Dice(7);
    let cells: Vec<_> = (0..64)
        .map(|at| cell(at * 5 + 4, Dice(at + 3), &mut dice))
        .collect();
    let cells: Vec<_> = cells
        .into_iter()
        .zip(0..)
        .map(|(mut cell, at)| {
            for layout in [&mut cell.layout, &mut cell.local_layout] {
                (layout.x, layout.y) = ((at % 8) as f32 * 30.0, (at / 8) as f32 * 30.0);
                (layout.width, layout.height) = (36.0, 36.0);
            }
            cell
        })
        .collect();
    root.children = Arc::new(cells.iter().map(|cell| cell.id).collect());
    let mut changed = cells[63].clone();
    let mut scene = UiScene::new();
    scene.apply_delta(std::iter::once(root).chain(cells), []);
    let mut paint = |scene: &UiScene| {
        let [logical, physical] = [[side; 2], [side; 2]];
        paint_scene_rgba(
            &device,
            &queue,
            &mut painter,
            scene,
            logical,
            physical.map(|side| side as u32),
            1.0,
        );
        painter.last_gpu_work().expect("a frame").draw_calls
    };
    let whole = paint(&scene);
    let mut layout = (*changed.source_style.layout).clone();
    layout.paint_colors = nana_ui_core::PaintColorSlots {
        background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
        ..Default::default()
    }
    .into();
    changed.source_style.layout = Arc::new(layout);
    scene.apply_delta([changed], []);
    let part = paint(&scene);
    assert!(
        whole > 12 && part * 2 < whole,
        "a cell in the corner: {part} draws, of the {whole} of the page"
    );
}
