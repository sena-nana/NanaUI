//! Shared Nana artwork for runtime icons and packaged ICO/ICNS resources.

use std::io::Cursor;
use std::sync::OnceLock;

/// Decode a PNG byte slice into unpremultiplied RGBA8 `(width, height, rgba)`.
pub(crate) fn decode_png_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    decoder.set_limits(png::Limits { bytes: 64 << 20 });
    let mut reader = decoder
        .read_info()
        .map_err(|error| format!("invalid PNG header: {error}"))?;
    let buf_size = reader
        .output_buffer_size()
        .ok_or_else(|| String::from("PNG output size overflows usize"))?;
    let mut buf = vec![0u8; buf_size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|error| format!("invalid PNG frame: {error}"))?;
    if info.width == 0 || info.height == 0 {
        return Err(String::from("PNG image has zero dimensions"));
    }
    let data = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|px| [px[0], px[1], px[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => data
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|px| [px[0], px[0], px[0], px[1]])
            .collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => {
            return Err(String::from("indexed PNG was not expanded to RGBA"));
        }
    };
    Ok((info.width, info.height, rgba))
}

fn sinc(t: f32) -> f32 {
    if t == 0.0 {
        1.0
    } else {
        let a = t * std::f32::consts::PI;
        a.sin() / a
    }
}

fn lanczos3(x: f32) -> f32 {
    if x.abs() < 3.0 {
        sinc(x) * sinc(x / 3.0)
    } else {
        0.0
    }
}

fn resample_weights(src_len: u32, dst_len: u32) -> Vec<(usize, Vec<f32>)> {
    let ratio = src_len as f32 / dst_len as f32;
    let sratio = if ratio < 1.0 { 1.0 } else { ratio };
    let src_support = 3.0 * sratio;
    (0..dst_len)
        .map(|out_i| {
            let input = (out_i as f32 + 0.5) * ratio;
            let left = ((input - src_support).floor() as i64).clamp(0, src_len as i64 - 1) as usize;
            let right = ((input + src_support).ceil() as i64).clamp(left as i64 + 1, src_len as i64)
                as usize;
            let center = input - 0.5;
            let mut weights = Vec::with_capacity(right - left);
            let mut sum = 0.0f32;
            for src_i in left..right {
                let w = lanczos3((src_i as f32 - center) / sratio);
                weights.push(w);
                sum += w;
            }
            if sum != 0.0 {
                for w in &mut weights {
                    *w /= sum;
                }
            }
            (left, weights)
        })
        .collect()
}

/// Resize straight or premultiplied RGBA8 buffer with separable Lanczos3 filtering.
pub(crate) fn resize_lanczos3_rgba(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> Vec<u8> {
    if (src_w, src_h) == (dst_w, dst_h) {
        return src.to_vec();
    }
    let x_weights = resample_weights(src_w, dst_w);
    let y_weights = resample_weights(src_h, dst_h);
    let sw = src_w as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;

    let mut vert = vec![[0.0f32; 4]; sw * dh];
    for (out_y, (left, weights)) in y_weights.iter().enumerate() {
        let out_row = out_y * sw;
        for x in 0..sw {
            let mut acc = [0.0f32; 4];
            for (k, &w) in weights.iter().enumerate() {
                let p = (left + k) * sw * 4 + x * 4;
                acc[0] += src[p] as f32 * w;
                acc[1] += src[p + 1] as f32 * w;
                acc[2] += src[p + 2] as f32 * w;
                acc[3] += src[p + 3] as f32 * w;
            }
            vert[out_row + x] = acc;
        }
    }

    let mut out = vec![0u8; dw * dh * 4];
    for (out_x, (left, weights)) in x_weights.iter().enumerate() {
        for y in 0..dh {
            let vert_row = y * sw;
            let mut acc = [0.0f32; 4];
            for (k, &w) in weights.iter().enumerate() {
                let px = vert[vert_row + left + k];
                acc[0] += px[0] * w;
                acc[1] += px[1] * w;
                acc[2] += px[2] * w;
                acc[3] += px[3] * w;
            }
            let p = (y * dw + out_x) * 4;
            out[p] = acc[0].clamp(0.0, 255.0).round() as u8;
            out[p + 1] = acc[1].clamp(0.0, 255.0).round() as u8;
            out[p + 2] = acc[2].clamp(0.0, 255.0).round() as u8;
            out[p + 3] = acc[3].clamp(0.0, 255.0).round() as u8;
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn blit_rgba_into(
    canvas: &mut [u8],
    canvas_w: u32,
    canvas_h: u32,
    src: &[u8],
    src_w: u32,
    src_h: u32,
    offset_x: u32,
    offset_y: u32,
) {
    let cw = canvas_w as usize;
    let ch = canvas_h as usize;
    let sw = src_w as usize;
    let sh = src_h as usize;
    let ox = offset_x as usize;
    let oy = offset_y as usize;
    for sy in 0..sh {
        let dy = oy + sy;
        if dy >= ch {
            break;
        }
        let copy_w = sw.min(cw.saturating_sub(ox));
        let src_start = sy * sw * 4;
        let dst_start = (dy * cw + ox) * 4;
        canvas[dst_start..dst_start + copy_w * 4]
            .copy_from_slice(&src[src_start..src_start + copy_w * 4]);
    }
}

/// Rasterize the default mark as unpremultiplied RGBA.
pub fn rasterize(size: u32) -> Vec<u8> {
    static SOURCE: OnceLock<(u32, u32, Vec<u8>)> = OnceLock::new();
    let (src_w, src_h, source) = SOURCE.get_or_init(|| {
        let (w, h, mut rgba) = decode_png_rgba(include_bytes!("../assets/nana.png"))
            .expect("bundled Nana icon must be a valid PNG");
        // Filter in premultiplied space to avoid dark fringes at transparent edges.
        for px in rgba.as_chunks_mut::<4>().0 {
            let alpha = u16::from(px[3]);
            for channel in &mut px[..3] {
                *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
        (w, h, rgba)
    });
    let size = size.max(1);
    // The source already has a small transparent border. A 90% image box puts
    // the visible plate at approximately 83% of the canvas, matching our grid.
    let content = ((size as f64 * 0.90).round() as u32).max(1);
    let scale = content as f64 / (*src_w).max(*src_h) as f64;
    let width = ((*src_w as f64 * scale).round() as u32).max(1);
    let height = ((*src_h as f64 * scale).round() as u32).max(1);
    let mut resized = resize_lanczos3_rgba(source, *src_w, *src_h, width, height);
    for px in resized.as_chunks_mut::<4>().0 {
        let alpha = u32::from(px[3]);
        for channel in &mut px[..3] {
            *channel = if alpha == 0 {
                0
            } else {
                (u32::from(*channel) * 255 + alpha / 2)
                    .checked_div(alpha)
                    .unwrap_or(0)
                    .min(255) as u8
            };
        }
    }
    let mut canvas = vec![0u8; (size * size * 4) as usize];
    blit_rgba_into(
        &mut canvas,
        size,
        size,
        &resized,
        width,
        height,
        (size - width) / 2,
        (size - height) / 2,
    );
    canvas
}

/// Side of the mark a window shows without an icon of its own.
#[cfg(any(test, feature = "runtime"))]
pub const RUNTIME_SIZE: u32 = 256;

/// The mark at [`RUNTIME_SIZE`], unpremultiplied RGBA: `rasterize` run ahead
/// of time (`tests::regenerate_runtime_mark`).
///
/// An application links this instead of the source artwork. The source is
/// about 0.9 MB and only [`rasterize`] reads it, which leaves it to the
/// packaging paths (ICO, ICNS) that run at build time.
#[cfg(any(test, feature = "runtime"))]
pub fn runtime_mark() -> Vec<u8> {
    let (width, height, rgba) = decode_png_rgba(include_bytes!("../assets/nana-256.png"))
        .expect("bundled runtime mark must be a valid PNG");
    debug_assert_eq!((width, height), (RUNTIME_SIZE, RUNTIME_SIZE));
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Resampling is floating point, so another target may round a channel
    /// the other way; anything past that means the source artwork changed
    /// and the runtime mark was not regenerated.
    #[test]
    fn runtime_mark_is_the_source_rasterized_at_its_size() {
        let ahead = runtime_mark();
        let now = rasterize(RUNTIME_SIZE);
        assert_eq!(ahead.len(), now.len());
        let drift = ahead
            .iter()
            .zip(&now)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        assert!(
            drift <= 2,
            "assets/nana-256.png is stale (channel drift {drift}); run \
             `cargo test -p nana-app-icon -- --ignored regenerate_runtime_mark`"
        );
    }

    #[test]
    #[ignore = "rewrites assets/nana-256.png from assets/nana.png"]
    fn regenerate_runtime_mark() {
        let png = crate::encode::png(RUNTIME_SIZE, RUNTIME_SIZE, &rasterize(RUNTIME_SIZE))
            .expect("runtime mark encodes");
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/nana-256.png");
        std::fs::write(path, png).expect("runtime mark is written");
    }

    #[test]
    fn mark_preserves_transparency_at_runtime_and_package_sizes() {
        for size in [16, 32, 48, 128, 256, 512] {
            let pixels = rasterize(size);
            assert_eq!(pixels.len(), (size * size * 4) as usize);
            assert!(pixels.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 245));
            for i in 0..size as usize {
                let side = size as usize;
                for index in [i, (side - 1) * side + i, i * side, i * side + side - 1] {
                    assert_eq!(pixels[index * 4 + 3], 0, "transparent margin at {size}px");
                }
            }
        }
    }
}
