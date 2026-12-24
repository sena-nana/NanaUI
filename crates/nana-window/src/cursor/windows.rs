use std::ffi::c_void;
use std::ptr;
use std::sync::Arc;

use raw_window_handle::HasWindowHandle;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, GetDC, ReleaseDC,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyCursor, HCURSOR, ICONINFO, SetCursor,
};
use windows::core::BOOL;

use super::{CursorBitmap, CustomCursorCapabilities, CustomCursorOutcome};
use crate::win32_hooks::Win32WindowHooks;

pub(crate) struct OwnedHcursor {
    handle: HCURSOR,
}

unsafe impl Send for OwnedHcursor {}
unsafe impl Sync for OwnedHcursor {}

impl Drop for OwnedHcursor {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            unsafe {
                let _ = DestroyCursor(self.handle);
            }
        }
    }
}

impl OwnedHcursor {
    pub(crate) fn raw(&self) -> HCURSOR {
        self.handle
    }
}

#[derive(Clone)]
pub(super) struct WindowsCursorHandle {
    owned: Arc<OwnedHcursor>,
}

pub(super) fn capabilities() -> CustomCursorCapabilities {
    CustomCursorCapabilities {
        supported: true,
        multi_dpi: true,
        max_edge: 256,
    }
}

pub(super) fn create_cursor(bitmap: &CursorBitmap) -> Result<WindowsCursorHandle, String> {
    let mut bgra = bitmap.rgba.to_vec();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let w = i32::from(bitmap.width);
    let h = i32::from(bitmap.height);
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [std::mem::zeroed()],
        };
        let hdc_screen = GetDC(None);
        if hdc_screen.is_invalid() {
            return Err("GetDC failed while creating custom cursor".into());
        }
        let mut bits: *mut c_void = ptr::null_mut();
        let hbm_color = CreateDIBSection(
            Some(hdc_screen),
            &raw const bmi,
            DIB_RGB_COLORS,
            &raw mut bits,
            None,
            0,
        );
        ReleaseDC(None, hdc_screen);
        let Ok(hbm_color) = hbm_color else {
            return Err("CreateDIBSection failed for custom cursor".into());
        };
        if bits.is_null() {
            let _ = DeleteObject(hbm_color.into());
            return Err("CreateDIBSection failed for custom cursor".into());
        }
        ptr::copy_nonoverlapping(bgra.as_ptr(), bits.cast::<u8>(), bgra.len());
        let mask_stride = ((w + 15) >> 4) << 1;
        let mask_bits = vec![0xffu8; (mask_stride * h) as usize];
        let hbm_mask = CreateBitmap(w, h, 1, 1, Some(mask_bits.as_ptr().cast()));
        if hbm_mask.is_invalid() {
            let _ = DeleteObject(hbm_color.into());
            return Err("CreateBitmap failed for custom cursor mask".into());
        }
        let icon_info = ICONINFO {
            fIcon: BOOL(0),
            xHotspot: u32::from(bitmap.hotspot[0]),
            yHotspot: u32::from(bitmap.hotspot[1]),
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let handle = CreateIconIndirect(&icon_info);
        let _ = DeleteObject(hbm_color.into());
        let _ = DeleteObject(hbm_mask.into());
        let Ok(handle) = handle else {
            return Err("CreateIconIndirect failed for custom cursor".into());
        };
        Ok(WindowsCursorHandle {
            owned: Arc::new(OwnedHcursor {
                handle: HCURSOR(handle.0),
            }),
        })
    }
}

fn hwnd_of<W: HasWindowHandle + ?Sized>(window: &W) -> Option<HWND> {
    crate::win32::hwnd(window)
}

pub(super) fn apply_custom_cursor<W: HasWindowHandle + ?Sized>(
    window: &W,
    handle: &WindowsCursorHandle,
    scale_milli: u32,
) -> CustomCursorOutcome {
    let Some(hwnd) = hwnd_of(window) else {
        return CustomCursorOutcome::Unsupported("missing Win32 HWND".into());
    };
    let Ok(hooks) = Win32WindowHooks::install_or_get(hwnd) else {
        return CustomCursorOutcome::Fallback("failed to install Win32 cursor hook".into());
    };
    *hooks.custom_cursor.borrow_mut() = Some(Arc::clone(&handle.owned));
    unsafe {
        SetCursor(Some(handle.owned.raw()));
    }
    CustomCursorOutcome::Applied { scale_milli }
}

pub(super) fn clear_custom_cursor<W: HasWindowHandle + ?Sized>(window: &W) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    if let Some(hooks) = Win32WindowHooks::get(hwnd) {
        *hooks.custom_cursor.borrow_mut() = None;
    }
}
