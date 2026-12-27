use std::path::PathBuf;
use std::sync::Arc;

use nana_ui_platform::{
    DataFormat, DataTransfer, HostServiceError, TransferCachePolicy, TransferError, TransferImage,
    TransferOrigin, TransferProvider, format_uri_list, parse_uri_list, path_to_file_uri,
};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardFormatNameW, GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT, DROPEFFECT_COPY};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::PCWSTR;

use super::{
    ClipboardSupport, custom_mime_to_win32_format_name, decode_cf_html, decode_png,
    decode_utf16_nul, encode_cf_html, encode_hdrop, encode_png, encode_utf16_nul,
    win32_format_name_to_custom_mime, win32_paths_from_uris,
};

pub(super) fn support() -> ClipboardSupport {
    ClipboardSupport {
        available: true,
        backend: "win32-clipboard",
        supports_change_count: true,
        supports_images: true,
        supports_html: true,
        supports_uri_list: true,
        supports_custom_formats: true,
        supports_lazy_read: true,
        reason: None,
    }
}

pub(super) fn change_count() -> Option<u64> {
    // SAFETY: GetClipboardSequenceNumber takes no arguments and has no preconditions.
    let seq = unsafe { GetClipboardSequenceNumber() };
    (seq != 0).then_some(u64::from(seq))
}

struct ClipboardGuard;

impl ClipboardGuard {
    fn open() -> Result<Self, HostServiceError> {
        // SAFETY: Passing NULL opens the clipboard associated with the current task.
        if unsafe { OpenClipboard(None) }.is_err() {
            return Err(HostServiceError::Busy);
        }
        Ok(Self)
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: Only constructed after a matching OpenClipboard succeeded.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn register_format(name: &str) -> Result<u32, HostServiceError> {
    let wide = encode_utf16_nul(name);
    // SAFETY: `wide` is NUL-terminated UTF-16.
    let id = unsafe { RegisterClipboardFormatW(PCWSTR(wide.as_ptr())) };
    if id == 0 {
        Err(HostServiceError::Failed)
    } else {
        Ok(id)
    }
}

fn format_name(format_id: u32) -> Option<String> {
    let mut buf = [0u16; 256];
    // SAFETY: `buf` is valid for 256 UTF-16 code units.
    let len = unsafe { GetClipboardFormatNameW(format_id, &mut buf) };
    if len <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

unsafe fn read_hglobal_bytes(handle: HANDLE, max_bytes: usize) -> Result<Vec<u8>, TransferError> {
    if handle.is_invalid() {
        return Err(TransferError::FormatNotAvailable);
    }
    let hglobal = HGLOBAL(handle.0);
    let size = unsafe { GlobalSize(hglobal) };
    if size == 0 {
        return Ok(Vec::new());
    }
    if size > max_bytes {
        return Err(TransferError::PayloadTooLarge { size, max_bytes });
    }
    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        return Err(TransferError::ProviderFailed("GlobalLock failed".into()));
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, size) }.to_vec();
    unsafe {
        let _ = GlobalUnlock(hglobal);
    }
    Ok(bytes)
}

unsafe fn write_hglobal_bytes(format_id: u32, bytes: &[u8]) -> Result<(), HostServiceError> {
    let alloc_size = bytes.len().max(1);
    let Ok(hglobal) = (unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, alloc_size) }) else {
        return Err(HostServiceError::Failed);
    };
    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        unsafe {
            let _ = GlobalFree(Some(hglobal));
        }
        return Err(HostServiceError::Failed);
    }
    if !bytes.is_empty() {
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
        }
    }
    unsafe {
        let _ = GlobalUnlock(hglobal);
    }
    // SAFETY: After SetClipboardData succeeds, the system owns `hglobal`.
    let res = unsafe { SetClipboardData(format_id, Some(HANDLE(hglobal.0))) };
    if res.is_err() {
        unsafe {
            let _ = GlobalFree(Some(hglobal));
        }
        return Err(HostServiceError::Failed);
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum WinReadKind {
    UnicodeText,
    CfHtml,
    Hdrop,
    RawBytes,
    DecodePngToRgba8,
    DibToPng,
    DibToRgba8,
}

struct WinClipboardLazyReader {
    expected_seq: u32,
    format_id: u32,
    kind: WinReadKind,
    max_bytes: usize,
}

impl TransferProvider for WinClipboardLazyReader {
    fn provide(&self, _format: &DataFormat) -> Result<Vec<u8>, TransferError> {
        let current_seq = unsafe { GetClipboardSequenceNumber() };
        if self.expected_seq != 0 && current_seq != self.expected_seq {
            return Err(TransferError::Cancelled);
        }
        let _guard = ClipboardGuard::open()
            .map_err(|_| TransferError::ProviderFailed("clipboard busy".into()))?;
        let Ok(handle) = (unsafe { GetClipboardData(self.format_id) }) else {
            return Err(TransferError::FormatNotAvailable);
        };
        if handle.is_invalid() {
            return Err(TransferError::FormatNotAvailable);
        }
        match self.kind {
            WinReadKind::UnicodeText => {
                let raw = unsafe { read_hglobal_bytes(handle, self.max_bytes.saturating_mul(2))? };
                let units: Vec<u16> = raw
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                let text = decode_utf16_nul(&units).into_bytes();
                if text.len() > self.max_bytes {
                    return Err(TransferError::PayloadTooLarge {
                        size: text.len(),
                        max_bytes: self.max_bytes,
                    });
                }
                Ok(text)
            }
            WinReadKind::CfHtml => {
                let raw = unsafe { read_hglobal_bytes(handle, self.max_bytes)? };
                let html = decode_cf_html(&raw).ok_or(TransferError::InvalidUtf8)?;
                Ok(html.into_bytes())
            }
            WinReadKind::Hdrop => {
                let hdrop = HDROP(handle.0);
                let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
                let mut uris = Vec::with_capacity(count as usize);
                for index in 0..count {
                    let len = unsafe { DragQueryFileW(hdrop, index, None) };
                    if len == 0 {
                        continue;
                    }
                    let mut buf = vec![0u16; len as usize + 1];
                    let written = unsafe { DragQueryFileW(hdrop, index, Some(&mut buf)) };
                    if written > 0 {
                        let path = String::from_utf16_lossy(&buf[..written as usize]);
                        uris.push(path_to_file_uri(&PathBuf::from(path)));
                    }
                }
                let encoded = format_uri_list(&uris).into_bytes();
                if encoded.len() > self.max_bytes {
                    return Err(TransferError::PayloadTooLarge {
                        size: encoded.len(),
                        max_bytes: self.max_bytes,
                    });
                }
                Ok(encoded)
            }
            WinReadKind::RawBytes => unsafe { read_hglobal_bytes(handle, self.max_bytes) },
            WinReadKind::DecodePngToRgba8 => {
                let bytes = unsafe { read_hglobal_bytes(handle, self.max_bytes)? };
                let image = decode_png(&bytes, self.max_bytes)?;
                Ok(image.to_rgba8_bytes())
            }
            WinReadKind::DibToPng => {
                let bytes = unsafe { read_hglobal_bytes(handle, self.max_bytes)? };
                encode_png(&decode_dib(&bytes, self.max_bytes)?)
            }
            WinReadKind::DibToRgba8 => {
                let bytes = unsafe { read_hglobal_bytes(handle, self.max_bytes)? };
                Ok(decode_dib(&bytes, self.max_bytes)?.to_rgba8_bytes())
            }
        }
    }
}

pub(super) fn read_transfer() -> Result<Option<DataTransfer>, HostServiceError> {
    let _guard = ClipboardGuard::open()?;
    let expected_seq = unsafe { GetClipboardSequenceNumber() };

    let mut transfer = DataTransfer::new(TransferOrigin::External);
    let max_bytes = transfer.max_bytes();
    let mut png_format_id: Option<u32> = None;
    let mut has_direct_rgba8 = false;
    let mut has_uri_list = false;

    let mut fmt_id = 0u32;
    loop {
        fmt_id = unsafe { EnumClipboardFormats(fmt_id) };
        if fmt_id == 0 {
            break;
        }
        if fmt_id == u32::from(CF_UNICODETEXT.0) {
            attach_lazy(
                &mut transfer,
                DataFormat::TextPlain,
                expected_seq,
                fmt_id,
                WinReadKind::UnicodeText,
                max_bytes,
            );
        } else if fmt_id == u32::from(CF_HDROP.0) && !has_uri_list {
            has_uri_list = true;
            attach_lazy(
                &mut transfer,
                DataFormat::TextUriList,
                expected_seq,
                fmt_id,
                WinReadKind::Hdrop,
                max_bytes,
            );
        } else if let Some(name) = format_name(fmt_id) {
            if name == "HTML Format" {
                attach_lazy(
                    &mut transfer,
                    DataFormat::TextHtml,
                    expected_seq,
                    fmt_id,
                    WinReadKind::CfHtml,
                    max_bytes,
                );
            } else if name == "PNG" {
                png_format_id = Some(fmt_id);
                attach_lazy(
                    &mut transfer,
                    DataFormat::ImagePng,
                    expected_seq,
                    fmt_id,
                    WinReadKind::RawBytes,
                    max_bytes,
                );
            } else if name == "text/uri-list" {
                has_uri_list = true;
                attach_lazy(
                    &mut transfer,
                    DataFormat::TextUriList,
                    expected_seq,
                    fmt_id,
                    WinReadKind::RawBytes,
                    max_bytes,
                );
            } else if name == custom_mime_to_win32_format_name("image/rgba8") {
                has_direct_rgba8 = true;
                attach_lazy(
                    &mut transfer,
                    DataFormat::ImageRgba8,
                    expected_seq,
                    fmt_id,
                    WinReadKind::RawBytes,
                    max_bytes,
                );
            } else if name == "application/octet-stream" {
                attach_lazy(
                    &mut transfer,
                    DataFormat::OctetStream,
                    expected_seq,
                    fmt_id,
                    WinReadKind::RawBytes,
                    max_bytes,
                );
            } else if let Some(custom) = win32_format_name_to_custom_mime(&name) {
                attach_lazy(
                    &mut transfer,
                    custom,
                    expected_seq,
                    fmt_id,
                    WinReadKind::RawBytes,
                    max_bytes,
                );
            }
        }
    }

    if let Some(png_id) = png_format_id
        && !has_direct_rgba8
    {
        attach_lazy(
            &mut transfer,
            DataFormat::ImageRgba8,
            expected_seq,
            png_id,
            WinReadKind::DecodePngToRgba8,
            max_bytes,
        );
    }

    // Many sources (the Print Screen key, older image tools) publish only a
    // bitmap. The system synthesizes CF_DIB from CF_BITMAP and CF_DIBV5, so one
    // availability check covers all three.
    if png_format_id.is_none()
        && !has_direct_rgba8
        && unsafe { IsClipboardFormatAvailable(u32::from(CF_DIB.0)) }.is_ok()
    {
        for (format, kind) in [
            (DataFormat::ImagePng, WinReadKind::DibToPng),
            (DataFormat::ImageRgba8, WinReadKind::DibToRgba8),
        ] {
            attach_lazy(
                &mut transfer,
                format,
                expected_seq,
                u32::from(CF_DIB.0),
                kind,
                max_bytes,
            );
        }
    }

    if transfer.is_empty() {
        Ok(None)
    } else {
        Ok(Some(transfer))
    }
}

fn attach_lazy(
    transfer: &mut DataTransfer,
    format: DataFormat,
    expected_seq: u32,
    format_id: u32,
    kind: WinReadKind,
    max_bytes: usize,
) {
    transfer.set_lazy(
        format,
        None,
        TransferCachePolicy::Cache,
        Arc::new(WinClipboardLazyReader {
            expected_seq,
            format_id,
            kind,
            max_bytes,
        }),
    );
}

/// Packs an image as a packed DIB: `BITMAPINFOHEADER` followed by bottom-up
/// 32bpp BGRA rows. Alpha is kept in the fourth byte for consumers that honor it.
fn encode_dib(image: &TransferImage) -> Vec<u8> {
    const HEADER_LEN: u32 = 40;
    let width = image.width as usize;
    let row_bytes = width * 4;
    let mut out = Vec::with_capacity(HEADER_LEN as usize + row_bytes * image.height as usize);
    out.extend_from_slice(&HEADER_LEN.to_le_bytes());
    out.extend_from_slice(&(image.width as i32).to_le_bytes());
    out.extend_from_slice(&(image.height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bit count
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&((row_bytes * image.height as usize) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 16]); // resolution and palette fields
    for row in image.rgba.chunks_exact(row_bytes.max(1)).rev() {
        for [r, g, b, a] in row.as_chunks::<4>().0 {
            out.extend_from_slice(&[*b, *g, *r, *a]);
        }
    }
    out
}

/// Unpacks a packed DIB (`BITMAPINFOHEADER` or a longer V4/V5 header) holding
/// uncompressed 24bpp or 32bpp pixels.
///
/// The fourth byte of a 32bpp `BI_RGB` pixel is formally reserved, and screen
/// captures leave it zero; it counts as alpha only when some pixel sets it.
fn decode_dib(bytes: &[u8], max_bytes: usize) -> Result<TransferImage, TransferError> {
    const BI_RGB: u32 = 0;
    const BI_BITFIELDS: u32 = 3;
    const INFO_HEADER_LEN: usize = 40;
    const V3_HEADER_LEN: usize = 56;

    let u32_at = |offset: usize| {
        bytes
            .get(offset..offset + 4)
            .map(|raw| u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
            .ok_or(TransferError::InvalidImageData)
    };
    let header_len = u32_at(0)? as usize;
    if header_len < INFO_HEADER_LEN {
        return Err(TransferError::InvalidImageData);
    }
    let width = u32_at(4)? as i32;
    let raw_height = u32_at(8)? as i32;
    let bit_count = u32_at(12)? >> 16;
    let compression = u32_at(16)?;
    let colors_used = u32_at(32)? as usize;
    if width <= 0 || raw_height == 0 || raw_height == i32::MIN {
        return Err(TransferError::InvalidImageData);
    }
    let top_down = raw_height < 0;
    let (width, height) = (width as usize, raw_height.unsigned_abs() as usize);

    let bytes_per_pixel = match (bit_count, compression) {
        (24, BI_RGB) => 3,
        (32, BI_RGB | BI_BITFIELDS) => 4,
        _ => return Err(TransferError::InvalidImageData),
    };
    // V3 and later headers carry the channel masks inside the header; a plain
    // BITMAPINFOHEADER with BI_BITFIELDS is followed by three mask words.
    let (masks, masks_after_header) = if compression == BI_BITFIELDS {
        let after = header_len < V3_HEADER_LEN;
        let base = if after { header_len } else { INFO_HEADER_LEN };
        let alpha = if after { 0 } else { u32_at(base + 12)? };
        (
            [u32_at(base)?, u32_at(base + 4)?, u32_at(base + 8)?, alpha],
            after,
        )
    } else {
        ([0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0xff00_0000], false)
    };
    let shifts = masks.map(|mask| mask.trailing_zeros());
    for (mask, shift) in masks.iter().zip(shifts).take(3) {
        if mask >> shift != 0xff {
            return Err(TransferError::InvalidImageData);
        }
    }
    let has_alpha_channel = masks[3] != 0 && masks[3] >> shifts[3] == 0xff;

    let rgba_len = width
        .checked_mul(height)
        .and_then(|px| px.checked_mul(4))
        .ok_or(TransferError::InvalidImageData)?;
    if rgba_len > max_bytes {
        return Err(TransferError::PayloadTooLarge {
            size: rgba_len,
            max_bytes,
        });
    }
    let stride = (width * bytes_per_pixel).div_ceil(4) * 4;
    let pixels_at = header_len
        + if masks_after_header { 12 } else { 0 }
        + colors_used
            .checked_mul(4)
            .ok_or(TransferError::InvalidImageData)?;
    let pixels = pixels_at
        .checked_add(stride * height)
        .and_then(|end| bytes.get(pixels_at..end))
        .ok_or(TransferError::InvalidImageData)?;

    let mut rgba = Vec::with_capacity(rgba_len);
    let mut any_alpha = false;
    for row in 0..height {
        let source_row = if top_down { row } else { height - 1 - row };
        let line = &pixels[source_row * stride..][..width * bytes_per_pixel];
        if bytes_per_pixel == 3 {
            for [b, g, r] in line.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[*r, *g, *b, 0xff]);
            }
        } else {
            for raw in line.as_chunks::<4>().0 {
                let pixel = u32::from_le_bytes(*raw);
                let channel = |index: usize| (pixel >> shifts[index]) as u8;
                let alpha = if has_alpha_channel { channel(3) } else { 0 };
                any_alpha |= alpha != 0;
                rgba.extend_from_slice(&[channel(0), channel(1), channel(2), alpha]);
            }
        }
    }
    if bytes_per_pixel == 4 && !any_alpha {
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel[3] = 0xff;
        }
    }
    TransferImage::new(width as u32, height as u32, rgba)
}

pub(super) fn write_transfer(transfer: &DataTransfer) -> Result<(), HostServiceError> {
    // Materialize and validate everything before emptying the OS clipboard so a
    // failed/cancelled lazy provider never discards existing user clipboard data.
    let mut staged: Vec<(u32, Vec<u8>)> = Vec::new();
    let mut png_source: Option<Arc<[u8]>> = None;
    let mut rgba_source: Option<Arc<[u8]>> = None;

    for format in transfer.formats() {
        let Some(bytes) = transfer
            .read_bytes(&format)
            .map_err(|_| HostServiceError::Failed)?
        else {
            continue;
        };
        match format {
            DataFormat::TextPlain => {
                let text = std::str::from_utf8(&bytes).map_err(|_| HostServiceError::Failed)?;
                let utf16 = encode_utf16_nul(text);
                let mut raw = Vec::with_capacity(utf16.len() * 2);
                for unit in utf16 {
                    raw.extend_from_slice(&unit.to_le_bytes());
                }
                staged.push((u32::from(CF_UNICODETEXT.0), raw));
            }
            DataFormat::TextHtml => {
                let html = std::str::from_utf8(&bytes).map_err(|_| HostServiceError::Failed)?;
                staged.push((register_format("HTML Format")?, encode_cf_html(html)));
            }
            DataFormat::TextUriList => {
                let list = std::str::from_utf8(&bytes).map_err(|_| HostServiceError::Failed)?;
                let paths = win32_paths_from_uris(&parse_uri_list(list));
                // Explorer and most applications only take files as CF_HDROP.
                // Reading back prefers the whole list, which also has links.
                if !paths.is_empty() {
                    staged.push((u32::from(CF_HDROP.0), encode_hdrop(&paths)));
                    staged.push((
                        register_format("Preferred DropEffect")?,
                        DROPEFFECT_COPY.0.to_le_bytes().to_vec(),
                    ));
                }
                staged.push((register_format("text/uri-list")?, bytes.to_vec()));
            }
            DataFormat::ImagePng => {
                png_source = Some(Arc::clone(&bytes));
                staged.push((register_format("PNG")?, bytes.to_vec()));
            }
            DataFormat::ImageRgba8 => {
                rgba_source = Some(Arc::clone(&bytes));
                staged.push((
                    register_format(&custom_mime_to_win32_format_name("image/rgba8"))?,
                    bytes.to_vec(),
                ));
            }
            DataFormat::OctetStream => {
                staged.push((register_format("application/octet-stream")?, bytes.to_vec()));
            }
            DataFormat::Custom(mime) => {
                staged.push((
                    register_format(&custom_mime_to_win32_format_name(&mime))?,
                    bytes.to_vec(),
                ));
            }
        }
    }

    // "PNG" only reaches apps that look for it; CF_DIB is the format every
    // Windows image consumer (Paint, Office, chat clients) understands, and the
    // system synthesizes CF_DIBV5 and CF_BITMAP from it on demand.
    let image = match (&png_source, &rgba_source) {
        (_, Some(rgba)) => {
            Some(TransferImage::from_rgba8_bytes(rgba).map_err(|_| HostServiceError::Failed)?)
        }
        // A PNG whose pixels exceed the transfer limit still goes out as PNG,
        // just without the bitmap twin.
        (Some(png), None) => match decode_png(png, transfer.max_bytes()) {
            Ok(image) => Some(image),
            Err(TransferError::PayloadTooLarge { .. }) => None,
            Err(_) => return Err(HostServiceError::Failed),
        },
        (None, None) => None,
    };
    if let Some(image) = image {
        if png_source.is_none() {
            let png = encode_png(&image).map_err(|_| HostServiceError::Failed)?;
            staged.push((register_format("PNG")?, png));
        }
        staged.push((u32::from(CF_DIB.0), encode_dib(&image)));
    }

    if staged.is_empty() {
        return Err(HostServiceError::Failed);
    }

    let _guard = ClipboardGuard::open()?;
    if unsafe { EmptyClipboard() }.is_err() {
        return Err(HostServiceError::Failed);
    }
    for (format_id, bytes) in &staged {
        unsafe { write_hglobal_bytes(*format_id, bytes)? };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dib_is_bottom_up_bgra_behind_a_bitmapinfoheader() {
        let image = TransferImage::new(
            2,
            2,
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16].as_slice(),
        )
        .unwrap();
        let dib = encode_dib(&image);
        assert_eq!(dib.len(), 40 + 16);
        assert_eq!(&dib[0..4], &40u32.to_le_bytes());
        assert_eq!(&dib[4..12], &[2, 0, 0, 0, 2, 0, 0, 0]);
        assert_eq!(&dib[14..16], &32u16.to_le_bytes());
        // Bottom row first, channels swapped to BGRA.
        assert_eq!(
            &dib[40..],
            &[11, 10, 9, 12, 15, 14, 13, 16, 3, 2, 1, 4, 7, 6, 5, 8]
        );
    }

    fn dib(width: i32, height: i32, bit_count: u16, compression: u32, tail: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&bit_count.to_le_bytes());
        out.extend_from_slice(&compression.to_le_bytes());
        out.extend_from_slice(&[0; 20]);
        out.extend_from_slice(tail);
        out
    }

    #[test]
    fn dib_written_for_other_apps_reads_back_as_the_same_pixels() {
        let image = TransferImage::new(
            2,
            2,
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16].as_slice(),
        )
        .unwrap();
        let decoded = decode_dib(&encode_dib(&image), usize::MAX).unwrap();
        assert_eq!((decoded.width, decoded.height), (2, 2));
        assert_eq!(&decoded.rgba[..], &image.rgba[..]);
    }

    #[test]
    fn dib_from_a_screen_capture_is_opaque_and_honors_row_order_and_padding() {
        // 32bpp with the reserved byte left zero, as Print Screen produces.
        let capture = dib(1, 2, 32, 0, &[3, 2, 1, 0, 6, 5, 4, 0]);
        let decoded = decode_dib(&capture, usize::MAX).unwrap();
        assert_eq!(&decoded.rgba[..], &[4, 5, 6, 255, 1, 2, 3, 255]);

        // 24bpp top-down: each 3-byte row is padded to four bytes.
        let top_down = dib(1, -2, 24, 0, &[3, 2, 1, 0, 6, 5, 4, 0]);
        let decoded = decode_dib(&top_down, usize::MAX).unwrap();
        assert_eq!(&decoded.rgba[..], &[1, 2, 3, 255, 4, 5, 6, 255]);
    }

    #[test]
    fn dib_with_trailing_channel_masks_uses_them() {
        let mut tail = Vec::new();
        for mask in [0x0000_00ffu32, 0x0000_ff00, 0x00ff_0000] {
            tail.extend_from_slice(&mask.to_le_bytes());
        }
        tail.extend_from_slice(&[1, 2, 3, 0]);
        let decoded = decode_dib(&dib(1, 1, 32, 3, &tail), usize::MAX).unwrap();
        assert_eq!(&decoded.rgba[..], &[1, 2, 3, 255]);
    }

    #[test]
    fn dib_that_is_palettized_truncated_or_oversized_is_refused() {
        assert!(matches!(
            decode_dib(&dib(1, 1, 8, 0, &[0; 8]), usize::MAX),
            Err(TransferError::InvalidImageData)
        ));
        assert!(matches!(
            decode_dib(&dib(2, 2, 32, 0, &[0; 8]), usize::MAX),
            Err(TransferError::InvalidImageData)
        ));
        assert!(matches!(
            decode_dib(&dib(2, 2, 32, 0, &[0; 16]), 15),
            Err(TransferError::PayloadTooLarge {
                size: 16,
                max_bytes: 15
            })
        ));
    }
}
