//! Border-image 9-slice tile packing and CPU linear-gradient texture baking.

use super::*;

const BORDER_IMAGE_LINEAR_SIZE: u32 = 64;

pub(super) fn prepare_border_image_tiles(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &mut UrlTextureCache,
    spec: Option<&BorderImageSpec>,
    box_w: f32,
    box_h: f32,
    work: Option<&crate::gpu_work::GpuWorkSink>,
) -> Option<(String, Vec<BorderImageTile>, bool)> {
    let spec = spec.filter(|spec| spec.paints_linear_or_url())?;
    let (key, image_w, image_h, premultiplied) = match &spec.source {
        BackgroundImage::Url { url, .. } => {
            if url.is_empty() {
                return None;
            }
            let (tex_w, tex_h) = cache.load_with_work(device, queue, url, work)?;
            (url.clone(), tex_w as f32, tex_h as f32, false)
        }
        BackgroundImage::Gradient(CssGradient::Linear(linear)) => {
            let key = linear_gradient_cache_key(linear);
            if !cache.contains_key(&key) {
                let rgba = rasterize_linear_gradient(linear, BORDER_IMAGE_LINEAR_SIZE);
                insert_linear_texture(
                    device,
                    queue,
                    cache,
                    &key,
                    BORDER_IMAGE_LINEAR_SIZE,
                    BORDER_IMAGE_LINEAR_SIZE,
                    &rgba,
                    work,
                );
            } else if cache.get(&key).is_some_and(Option::is_none) {
                return None;
            }
            (key, box_w, box_h, true)
        }
        BackgroundImage::Gradient(CssGradient::Radial(_)) => return None,
    };
    let tiles = spec.tiles(image_w, image_h, box_w, box_h);
    if tiles.is_empty() {
        None
    } else {
        Some((key, tiles, premultiplied))
    }
}

/// Closes the seams between the tiles of a nine-slice whose quads the vertex
/// stage does not snap (a scaled, rotated or animated box).
///
/// Each tile is a quad of its own and ramps every edge over one device pixel.
/// Where two tiles meet inside a pixel both cover it only in part, and the
/// two partial covers leave up to a quarter of the backdrop showing: a hairline
/// along every slice line.
///
/// Under a scale and a translation the slice lines move onto device pixel
/// boundaries, at most half a pixel away, so no pixel is shared and each
/// keeps exactly one tile. Under any other transform a slice line crosses
/// pixels wherever it is put; there each tile grows half a device pixel past
/// it instead, its image continuing, so the two together cover the line
/// (twice for a translucent image, which is a fainter mark than the gap).
pub(super) fn seal_border_image_seams(
    tiles: &mut Vec<BorderImageTile>,
    origin: [f32; 2],
    size: [f32; 2],
    affine: [f32; 6],
    persp: [f32; 2],
    scale: f32,
) {
    const EDGE: f32 = 1.0e-3;
    let [a, b, c, d, e, f] = affine;
    let axis_aligned = b.abs() <= 1.0e-6
        && c.abs() <= 1.0e-6
        && persp[0].abs() <= 1.0e-8
        && persp[1].abs() <= 1.0e-8
        && a.abs() > 1.0e-6
        && d.abs() > 1.0e-6
        && scale > 0.0;
    let device = image_device_scale(affine, scale);
    for axis in 0..2 {
        let (gain, shift) = if axis == 0 { (a, e) } else { (d, f) };
        let extent = size[axis];
        let interior = |at: f32| at > EDGE && at < extent - EDGE;
        // A slice line, in the box, on the nearest device pixel boundary.
        let on_grid = |at: f32| {
            let pixel = ((gain * (origin[axis] + at) + shift) * scale).round();
            ((pixel / scale - shift) / gain - origin[axis]).clamp(0.0, extent)
        };
        let overlap = 0.5 / device[axis];
        for tile in tiles.iter_mut() {
            let (start, length, uv0, uv1) = if axis == 0 {
                (tile.dest_x, tile.dest_w, tile.u0, tile.u1)
            } else {
                (tile.dest_y, tile.dest_h, tile.v0, tile.v1)
            };
            let end = start + length;
            let per_px = (uv1 - uv0) / length.max(1.0e-6);
            let (mut new_start, mut new_end, mut new_uv0, mut new_uv1) = (start, end, uv0, uv1);
            if interior(start) {
                if axis_aligned {
                    new_start = on_grid(start);
                } else {
                    new_start = start - overlap;
                    new_uv0 = (uv0 - overlap * per_px).clamp(0.0, 1.0);
                }
            }
            if interior(end) {
                if axis_aligned {
                    new_end = on_grid(end);
                } else {
                    new_end = end + overlap;
                    new_uv1 = (uv1 + overlap * per_px).clamp(0.0, 1.0);
                }
            }
            let new_length = (new_end - new_start).max(0.0);
            if axis == 0 {
                (tile.dest_x, tile.dest_w, tile.u0, tile.u1) =
                    (new_start, new_length, new_uv0, new_uv1);
            } else {
                (tile.dest_y, tile.dest_h, tile.v0, tile.v1) =
                    (new_start, new_length, new_uv0, new_uv1);
            }
        }
    }
    // A slice thinner than half a device pixel has no pixel left to paint.
    tiles.retain(|tile| tile.dest_w > 1.0e-4 && tile.dest_h > 1.0e-4);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn insert_linear_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &mut UrlTextureCache,
    key: &str,
    width: u32,
    height: u32,
    rgba: &[[f32; 4]],
    work: Option<&crate::gpu_work::GpuWorkSink>,
) {
    let texture = scene_paint::url_texture_cache::upload_generated_linear_with_work(
        device,
        queue,
        (width, height, rgba),
        work,
    );
    cache.insert(key.to_string(), texture);
}

pub(super) fn linear_gradient_cache_key(linear: &LinearGradient) -> String {
    // Border-image gradients are rasterized from every stop, even when a
    // caller supplies more than the usual eight-stop CSS shape. Include the
    // complete resolved input in the key so a later stop cannot reuse a stale
    // fp16 texture from an otherwise identical prefix.
    let mut key = format!(
        "nana:border-image-linear:{:08x}:{}",
        linear.angle_deg.to_bits(),
        linear.stops.len()
    );
    for stop in &linear.stops {
        let color = pack_paint_color(stop.color);
        key.push_str(&format!(
            ":{:08x},{:08x},{:08x},{:08x},{:08x}",
            stop.position.to_bits(),
            color[0].to_bits(),
            color[1].to_bits(),
            color[2].to_bits(),
            color[3].to_bits()
        ));
    }
    key
}

pub(super) fn rasterize_linear_gradient(linear: &LinearGradient, size: u32) -> Vec<[f32; 4]> {
    let mut rgba = vec![[0.0; 4]; (size * size) as usize];
    let size_f = size as f32;
    for y in 0..size {
        for x in 0..size {
            let t = cpu_gradient_t(
                (x as f32 + 0.5) / size_f,
                (y as f32 + 0.5) / size_f,
                linear.angle_deg,
            );
            let color = sample_css_gradient_stops(t, &linear.stops);
            // Keep premultiplied linear scRGB values here. The generated
            // border texture is uploaded as Rgba16Float below; converting to
            // RGBA8 would lose negative channels and highlights above 1
            // before composition.
            rgba[(y * size + x) as usize] =
                [color[0], color[1], color[2], color[3].clamp(0.0, 1.0)];
        }
    }
    rgba
}

pub(super) fn cpu_gradient_t(lx: f32, ly: f32, angle_deg: f32) -> f32 {
    let rad = angle_deg * 0.017453292;
    let axis_x = rad.sin();
    let axis_y = -rad.cos();
    let denom = axis_x.abs() + axis_y.abs();
    if denom <= 0.0001 {
        return 0.5;
    }
    ((lx - 0.5) * axis_x / denom + (ly - 0.5) * axis_y / denom + 0.5).clamp(0.0, 1.0)
}
