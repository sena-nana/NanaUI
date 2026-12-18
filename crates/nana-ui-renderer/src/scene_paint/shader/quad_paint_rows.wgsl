// Optional vec4 rows for QuadPaintData. Polygon clips and presentation
// masks share this pool: polygons occupy four rows, while each masked paint
// reserves four rows holding two presentation slots and their target rects.
@group(0) @binding(5)
var<storage, read> quad_paint_rows: array<vec4<f32>>;

fn quad_paint_polygon_count(paint: QuadPaintData) -> u32 {
    return min(paint.polygon_count & 0x0fu, 8u);
}

fn quad_paint_polygon_rows(paint: QuadPaintData) -> array<vec4<f32>, 4> {
    let start = paint.polygon_count >> 4u;
    return array<vec4<f32>, 4>(
        quad_paint_rows[start],
        quad_paint_rows[start + 1u],
        quad_paint_rows[start + 2u],
        quad_paint_rows[start + 3u],
    );
}

fn quad_presentation_params(paint: QuadPaintData, slot: u32) -> vec4<f32> {
    let start = paint.url_tex_index >> 3u;
    return quad_paint_rows[start + slot];
}

fn quad_presentation_target(paint: QuadPaintData, slot: u32) -> vec4<f32> {
    let start = paint.url_tex_index >> 3u;
    return quad_paint_rows[start + 2u + slot];
}
