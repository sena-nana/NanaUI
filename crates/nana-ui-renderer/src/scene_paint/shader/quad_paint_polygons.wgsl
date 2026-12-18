// Polygon clip vertices for QuadPaintData. A polygon uses four vec4 rows,
// holding up to eight vertices packed as xy/zw pairs.
@group(0) @binding(5)
var<storage, read> quad_paint_polygons: array<vec4<f32>>;

fn quad_paint_polygon_count(paint: QuadPaintData) -> u32 {
    return min(paint.polygon_count & 0x0fu, 8u);
}

fn quad_paint_polygon_rows(paint: QuadPaintData) -> array<vec4<f32>, 4> {
    let start = paint.polygon_count >> 4u;
    return array<vec4<f32>, 4>(
        quad_paint_polygons[start],
        quad_paint_polygons[start + 1u],
        quad_paint_polygons[start + 2u],
        quad_paint_polygons[start + 3u],
    );
}
