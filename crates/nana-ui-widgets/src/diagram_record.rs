//! Recording laid-out diagrams against the theme, shared by Markdown fences
//! and [`crate::DiagramView`].
//!
//! A [`DiagramScene`] is theme-neutral; [`record`] turns it into a
//! [`PaintRecording`] against the installed theme, which the scene
//! tessellates into vector meshes. A theme switch re-records without laying
//! the diagram out again.

use std::sync::Arc;

use nana_ui_core::{CompiledTheme, SemanticPalette};
use nana_ui_diagram::geom::Verb;
use nana_ui_diagram::{
    Align, Cap, Corner, Dash, DiagramScene, Geom, Ink, Item, Join, StrokeWidth, Tone,
};

use nana_ui_runtime::{LayoutBox, TextHorizontalAlignment, TextVerticalAlignment, UiWorld};
use nana_ui_runtime::{
    LineCap, LineJoin, PaintColor, PaintContext, PaintPath, PaintRecording, PaintState, PaintText,
    Painter, StrokeStyle,
};

/// A laid-out diagram recorded against a theme at the size it is shown.
#[derive(Clone, Debug)]
pub struct DiagramDrawing {
    pub(crate) scene: Arc<DiagramScene>,
    pub recording: Arc<PaintRecording>,
    /// Size of the recording: the natural size times `scale`.
    pub size: [f32; 2],
    /// How far the diagram was scaled down to fit its column.
    pub scale: f32,
}

impl PartialEq for DiagramDrawing {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.scene, &other.scene) && Arc::ptr_eq(&self.recording, &other.recording)
    }
}

/// Record `scene` against `theme`, scaled by `scale` (at most 1). Geometry
/// and type shrink together; hairlines keep their width so a narrow column
/// does not wash the lines out.
pub(crate) fn record(
    scene: &Arc<DiagramScene>,
    theme: &CompiledTheme,
    scale: f32,
) -> DiagramDrawing {
    let scale = if scale.is_finite() {
        scale.clamp(0.05, 1.0)
    } else {
        1.0
    };
    let painter = DiagramPainter {
        scene: Arc::clone(scene),
        series: theme.palette().series_palette().into(),
        palette: theme.palette(),
        hairline: theme.border().hairline,
        scale,
    };
    let size = [scene.size[0] * scale, scene.size[1] * scale];
    let recording = nana_ui_runtime::record_paint(&painter, theme, size, PaintState::default());
    DiagramDrawing {
        scene: Arc::clone(scene),
        recording: Arc::new(recording),
        size,
        scale,
    }
}

struct DiagramPainter {
    scene: Arc<DiagramScene>,
    series: Arc<[[f32; 4]]>,
    palette: SemanticPalette,
    hairline: f32,
    scale: f32,
}

impl DiagramPainter {
    fn color(&self, cx: &PaintContext<'_>, ink: Ink) -> PaintColor {
        match ink {
            Ink::Role(role) => PaintColor::Role(role),
            Ink::Mix(mix) => PaintColor::Mix(mix),
            Ink::Rgba(rgba) => PaintColor::Rgba(rgba),
            Ink::Series { index, tone } => {
                let base = if self.series.is_empty() {
                    self.palette.text.as_rgba_array()
                } else {
                    self.series[usize::from(index) % self.series.len()]
                };
                PaintColor::Rgba(match tone {
                    Tone::Solid => base,
                    Tone::Soft => {
                        let surface = cx.color(nana_ui_core::SemanticColorRole::Surface);
                        let t = 0.22;
                        [
                            surface[0] + (base[0] - surface[0]) * t,
                            surface[1] + (base[1] - surface[1]) * t,
                            surface[2] + (base[2] - surface[2]) * t,
                            1.0,
                        ]
                    }
                    Tone::On => {
                        let l = 0.2126 * base[0] + 0.7152 * base[1] + 0.0722 * base[2];
                        if l > 0.55 {
                            [0.1, 0.1, 0.12, 1.0]
                        } else {
                            [1.0, 1.0, 1.0, 1.0]
                        }
                    }
                })
            }
        }
    }

    fn width(&self, width: StrokeWidth) -> f32 {
        match width {
            StrokeWidth::Hairline => self.hairline,
            StrokeWidth::Thick => self.hairline * 2.0,
            StrokeWidth::Px(px) => (px * self.scale).max(self.hairline.min(px)),
        }
    }

    fn rect(&self, rect: &nana_ui_diagram::Rect) -> nana_ui_diagram::Rect {
        let s = self.scale;
        nana_ui_diagram::Rect::new(rect.x * s, rect.y * s, rect.w * s, rect.h * s)
    }

    fn path(&self, cx: &PaintContext<'_>, geom: &Geom) -> PaintPath {
        let s = self.scale;
        match geom {
            Geom::Rect { rect, corner } => {
                let mut path = PaintPath::new();
                let r = self.rect(rect);
                let radius = radius(cx, *corner, r.w, r.h);
                path.rounded_rect(layout_box(&r), [radius; 4]);
                path
            }
            Geom::Ellipse(rect) => {
                let mut path = PaintPath::new();
                path.ellipse(layout_box(&self.rect(rect)));
                path
            }
            Geom::Path(_) if s != 1.0 => path_of(cx, geom).transformed([s, 0.0, 0.0, s, 0.0, 0.0]),
            Geom::Path(_) => path_of(cx, geom),
        }
    }
}

fn path_of(cx: &PaintContext<'_>, geom: &Geom) -> PaintPath {
    let mut path = PaintPath::new();
    match geom {
        Geom::Rect { rect, corner } => {
            let r = radius(cx, *corner, rect.w, rect.h);
            path.rounded_rect(layout_box(rect), [r; 4]);
        }
        Geom::Ellipse(rect) => {
            path.ellipse(layout_box(rect));
        }
        Geom::Path(data) => {
            for verb in &data.verbs {
                match *verb {
                    Verb::Move(p) => {
                        path.move_to(p[0], p[1]);
                    }
                    Verb::Line(p) => {
                        path.line_to(p[0], p[1]);
                    }
                    Verb::Quad(c, p) => {
                        path.quad_to(c[0], c[1], p[0], p[1]);
                    }
                    Verb::Cubic(a, b, p) => {
                        path.cubic_to(a[0], a[1], b[0], b[1], p[0], p[1]);
                    }
                    Verb::Close => {
                        path.close();
                    }
                }
            }
        }
    }
    path
}

fn radius(cx: &PaintContext<'_>, corner: Corner, w: f32, h: f32) -> f32 {
    let r = match corner {
        Corner::None => 0.0,
        Corner::Px(px) => px,
        Corner::Tier(tier) => cx.radius(tier),
    };
    r.min(w / 2.0).min(h / 2.0).max(0.0)
}

fn layout_box(rect: &nana_ui_diagram::Rect) -> LayoutBox {
    LayoutBox {
        x: rect.x,
        y: rect.y,
        width: rect.w,
        height: rect.h,
    }
}

impl Painter for DiagramPainter {
    fn paint(&self, cx: &mut PaintContext<'_>) {
        for item in &self.scene.items {
            match item {
                Item::Shape { geom, fill, stroke } => {
                    let solid_rect = matches!(geom, Geom::Rect { .. })
                        && stroke.is_none_or(|s| s.dash == Dash::Solid);
                    if let (true, Geom::Rect { rect, corner }) = (solid_rect, geom) {
                        let rect = &self.rect(rect);
                        let r = radius(cx, *corner, rect.w, rect.h);
                        let mut paint = nana_ui_runtime::BoxPaint {
                            fill: fill.map(|ink| self.color(cx, ink).into()),
                            ..Default::default()
                        };
                        if let Some(s) = stroke {
                            paint = paint.border(self.color(cx, s.ink), self.width(s.width));
                        }
                        cx.rounded_rect(layout_box(rect), r, paint);
                        continue;
                    }
                    let path = self.path(cx, geom);
                    if let Some(ink) = fill {
                        let color = self.color(cx, *ink);
                        cx.fill_path(&path, color);
                    }
                    if let Some(s) = stroke {
                        let width = self.width(s.width);
                        let mut style = StrokeStyle::new(width)
                            .cap(match s.cap {
                                Cap::Butt => LineCap::Butt,
                                Cap::Round => LineCap::Round,
                                Cap::Square => LineCap::Square,
                            })
                            .join(match s.join {
                                Join::Miter => LineJoin::Miter,
                                Join::Round => LineJoin::Round,
                                Join::Bevel => LineJoin::Bevel,
                            });
                        match s.dash {
                            Dash::Solid => {}
                            Dash::Dashed => style = style.dash(vec![width * 5.0, width * 3.5], 0.0),
                            Dash::Dotted => {
                                style = style
                                    .dash(vec![width.max(1.0) * 0.01, width.max(1.0) * 3.0], 0.0)
                            }
                        }
                        let color = self.color(cx, s.ink);
                        cx.stroke_path(&path, style, color);
                    }
                }
                Item::Text {
                    rect,
                    text,
                    font,
                    ink,
                    align,
                } => {
                    // A little slack keeps rounding from eliding a run the
                    // layout measured to fit.
                    let rect = &self.rect(rect);
                    let size = font.size * self.scale;
                    let slack = size * 0.5;
                    let horizontal = match align {
                        Align::Start => TextHorizontalAlignment::Start,
                        Align::Center => TextHorizontalAlignment::Center,
                        Align::End => TextHorizontalAlignment::End,
                    };
                    let x = match align {
                        Align::Start => rect.x,
                        Align::Center => rect.x - slack / 2.0,
                        Align::End => rect.x - slack,
                    };
                    let color = self.color(cx, *ink);
                    cx.text(
                        LayoutBox {
                            x,
                            y: rect.y,
                            width: rect.w + slack,
                            height: rect.h,
                        },
                        PaintText::new(text.clone())
                            .color(color)
                            .size(size)
                            .weight(font.weight)
                            .italic(font.italic)
                            .line_height(rect.h)
                            .align(horizontal, TextVerticalAlignment::Center),
                    );
                }
                Item::ClipBegin(geom) => {
                    let path = self.path(cx, geom);
                    cx.push_clip(&path);
                }
                Item::ClipEnd => cx.pop_clip(),
            }
        }
    }

    fn paint_key(&self) -> u64 {
        Arc::as_ptr(&self.scene) as u64 ^ u64::from(self.scale.to_bits()).rotate_left(32)
    }
}

impl DiagramDrawing {
    /// A laid-out diagram recorded against the installed theme, reused
    /// until the palette epoch moves.
    pub(crate) fn project(
        world: &UiWorld,
        scene: &Arc<DiagramScene>,
        scale: f32,
    ) -> DiagramDrawing {
        let epoch = nana_ui_runtime::__framework::world_palette_epoch(world);
        if let Some(cached) = nana_ui_runtime::__framework::world_with_vec_cache::<
            (u64, DiagramDrawing),
            _,
        >(world, |held| {
            held.retain(|(e, _)| *e == epoch);
            held.iter()
                .find(|(_, d)| Arc::ptr_eq(&d.scene, scene) && d.scale == scale)
                .map(|(_, drawing)| drawing.clone())
        }) {
            return cached;
        }
        let drawing = record(scene, world.theme(), scale);
        nana_ui_runtime::__framework::world_with_vec_cache::<(u64, DiagramDrawing), _>(
            world,
            |held| {
                if held.len() >= 64 {
                    held.remove(0);
                }
                held.push((epoch, drawing.clone()));
            },
        );
        drawing
    }
}
