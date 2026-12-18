use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLACK_BRUSH, BeginPaint, BitBlt, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DEFAULT_CHARSET, DIB_RGB_COLORS, DeleteDC, DeleteObject, Ellipse, EndPaint,
    FW_MEDIUM, GetDC, GetDIBits, GetDeviceCaps, GetStockObject, HBRUSH, HFONT, InvalidateRect,
    LOGPIXELSX, LineTo, MONITOR_DEFAULTTONEAREST, MonitorFromPoint, MoveToEx, NULL_BRUSH,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, Rectangle, ReleaseDC, SRCCOPY, SelectObject,
    SetBkMode, SetTextColor, StretchDIBits, TRANSPARENT, TextOutW, WHITE_PEN,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_SPACE, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, HCURSOR, HWND_TOPMOST,
    IDC_CROSS, LWA_ALPHA, LoadCursorW, MSG, PostMessageW, PostQuitMessage, RegisterClassExW,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOW,
    SW_SHOWNA, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetCursor, SetCursorPos, SetForegroundWindow,
    SetLayeredWindowAttributes, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TranslateMessage, UnregisterClassW, WDA_EXCLUDEFROMCAPTURE, WM_CLOSE, WM_CREATE,
    WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN,
    WM_MOUSEMOVE, WM_NCCREATE, WM_PAINT, WM_RBUTTONDOWN, WM_SETCURSOR, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::PCWSTR;

use crate::color_sampler::{
    ColorSamplerError, ColorSamplerHandle, ColorSamplerResult, hex_rgb_u8, srgb_u8_to_rgb,
};
use crate::win32::wide;

const LOUPE_GRID: i32 = 11;
const LOUPE_CELL_BASE: i32 = 12;
const LOUPE_PAD_BASE: i32 = 10;
const LOUPE_FOOTER_BASE: i32 = 34;
const LOUPE_OFFSET_BASE: i32 = 20;

static CLASS_SEQUENCE: AtomicU64 = AtomicU64::new(1);

type CompletionFn = Box<dyn FnOnce(ColorSamplerResult) + Send>;
type SharedCompletion = Arc<Mutex<Option<CompletionFn>>>;

fn class_names(request_id: u64, seq: u64) -> (String, String) {
    (
        format!("NanaColorSamplerOverlay_{request_id}_{seq}"),
        format!("NanaColorSamplerLoupe_{request_id}_{seq}"),
    )
}

fn take_completion(slot: &SharedCompletion) -> Option<CompletionFn> {
    slot.lock().map_or(None, |mut guard| guard.take())
}

struct CancelState {
    cancelled: AtomicBool,
    overlay_hwnd: AtomicIsize,
}

impl CancelState {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        let raw = self.overlay_hwnd.load(Ordering::Acquire);
        if raw != 0 {
            // SAFETY: `overlay_hwnd` stores a live Win32 HWND created on the sampler thread until `WM_DESTROY`.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(raw as *mut c_void)),
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

#[derive(Clone, Copy)]
struct VirtualRect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

struct ScreenBuffer {
    rect: VirtualRect,
    bgra: Vec<u8>,
}

impl ScreenBuffer {
    fn capture(rect: VirtualRect) -> Option<Self> {
        if rect.w <= 0 || rect.h <= 0 {
            return None;
        }
        let len = usize::try_from(rect.w)
            .ok()?
            .checked_mul(usize::try_from(rect.h).ok()?)?
            .checked_mul(4)?;
        let mut bgra = vec![0u8; len];
        // SAFETY: Captures the virtual desktop surface into a top-down 32bpp DIB using valid GDI handles.
        unsafe {
            let screen = GetDC(None);
            if screen.is_invalid() {
                return None;
            }
            let mem_dc = CreateCompatibleDC(Some(screen));
            let bmp = CreateCompatibleBitmap(screen, rect.w, rect.h);
            let ok = if !mem_dc.is_invalid() && !bmp.is_invalid() {
                let prev = SelectObject(mem_dc, bmp.into());
                let blt = BitBlt(
                    mem_dc,
                    0,
                    0,
                    rect.w,
                    rect.h,
                    Some(screen),
                    rect.x,
                    rect.y,
                    SRCCOPY,
                );
                let mut bmi: BITMAPINFO = std::mem::zeroed();
                bmi.bmiHeader = top_down_bmi(rect.w, rect.h);
                let rows = if blt.is_ok() {
                    GetDIBits(
                        mem_dc,
                        bmp,
                        0,
                        rect.h as u32,
                        Some(bgra.as_mut_ptr().cast()),
                        &mut bmi,
                        DIB_RGB_COLORS,
                    )
                } else {
                    0
                };
                SelectObject(mem_dc, prev);
                rows > 0
            } else {
                false
            };
            if !bmp.is_invalid() {
                let _ = DeleteObject(bmp.into());
            }
            if !mem_dc.is_invalid() {
                let _ = DeleteDC(mem_dc);
            }
            ReleaseDC(None, screen);
            ok.then_some(Self { rect, bgra })
        }
    }

    fn pixel_bgra(&self, sx: i32, sy: i32) -> [u8; 4] {
        let rx = sx - self.rect.x;
        let ry = sy - self.rect.y;
        if rx < 0 || ry < 0 || rx >= self.rect.w || ry >= self.rect.h {
            return [24, 24, 27, 255];
        }
        let idx = ((ry as usize) * (self.rect.w as usize) + (rx as usize)) * 4;
        self.bgra
            .get(idx..idx + 4)
            .map_or([24, 24, 27, 255], |s| [s[0], s[1], s[2], 255])
    }
}

fn top_down_bmi(w: i32, h: i32) -> BITMAPINFOHEADER {
    BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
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
    }
}

fn capture_patch(
    rect: &VirtualRect,
    fallback: Option<&ScreenBuffer>,
    cx: i32,
    cy: i32,
) -> (Vec<u8>, [u8; 3]) {
    let half = LOUPE_GRID / 2;
    let total = (LOUPE_GRID * LOUPE_GRID * 4) as usize;
    let mut patch = vec![0u8; total];

    if let Some(buf) = fallback {
        for py in 0..LOUPE_GRID {
            for px in 0..LOUPE_GRID {
                let c = buf.pixel_bgra(cx - half + px, cy - half + py);
                let idx = ((py * LOUPE_GRID + px) * 4) as usize;
                patch[idx..idx + 4].copy_from_slice(&c);
            }
        }
    } else {
        // SAFETY: Reads an 11x11 live desktop patch around `(cx, cy)` when `WDA_EXCLUDEFROMCAPTURE` hides our windows.
        unsafe {
            let screen = GetDC(None);
            if !screen.is_invalid() {
                let mem_dc = CreateCompatibleDC(Some(screen));
                let bmp = CreateCompatibleBitmap(screen, LOUPE_GRID, LOUPE_GRID);
                if !mem_dc.is_invalid() && !bmp.is_invalid() {
                    let prev = SelectObject(mem_dc, bmp.into());
                    let blt = BitBlt(
                        mem_dc,
                        0,
                        0,
                        LOUPE_GRID,
                        LOUPE_GRID,
                        Some(screen),
                        cx - half,
                        cy - half,
                        SRCCOPY,
                    );
                    if blt.is_ok() {
                        let mut bmi: BITMAPINFO = std::mem::zeroed();
                        bmi.bmiHeader = top_down_bmi(LOUPE_GRID, LOUPE_GRID);
                        GetDIBits(
                            mem_dc,
                            bmp,
                            0,
                            LOUPE_GRID as u32,
                            Some(patch.as_mut_ptr().cast()),
                            &mut bmi,
                            DIB_RGB_COLORS,
                        );
                    }
                    SelectObject(mem_dc, prev);
                }
                if !bmp.is_invalid() {
                    let _ = DeleteObject(bmp.into());
                }
                if !mem_dc.is_invalid() {
                    let _ = DeleteDC(mem_dc);
                }
                ReleaseDC(None, screen);
            }
        }
        // Fill off-screen coordinates with a dark border color.
        for py in 0..LOUPE_GRID {
            for px in 0..LOUPE_GRID {
                let sx = cx - half + px;
                let sy = cy - half + py;
                if sx < rect.x || sy < rect.y || sx >= rect.x + rect.w || sy >= rect.y + rect.h {
                    let idx = ((py * LOUPE_GRID + px) * 4) as usize;
                    patch[idx..idx + 4].copy_from_slice(&[24, 24, 27, 255]);
                }
            }
        }
    }

    let center_idx = ((half * LOUPE_GRID + half) * 4) as usize;
    let b = patch[center_idx];
    let g = patch[center_idx + 1];
    let r = patch[center_idx + 2];
    (patch, [r, g, b])
}

struct SamplerWindowState {
    request_id: u64,
    virtual_rect: VirtualRect,
    fallback: Option<ScreenBuffer>,
    cancel_state: Arc<CancelState>,
    overlay_hwnd: HWND,
    loupe_hwnd: HWND,
    scale: i32,
    loupe_w: i32,
    loupe_h: i32,
    cursor_x: i32,
    cursor_y: i32,
    crosshair_cursor: HCURSOR,
    completion: SharedCompletion,
}

impl SamplerWindowState {
    fn finish(&mut self, result: ColorSamplerResult) {
        if let Some(done) = take_completion(&self.completion) {
            done(result);
        }
        // SAFETY: Runs on the owning Win32 thread to release mouse capture and close both sampler windows.
        unsafe {
            let _ = ReleaseCapture();
            if !self.loupe_hwnd.is_invalid() {
                let loupe = self.loupe_hwnd;
                self.loupe_hwnd = HWND::default();
                let _ = DestroyWindow(loupe);
            }
            if !self.overlay_hwnd.is_invalid() {
                let overlay = self.overlay_hwnd;
                self.overlay_hwnd = HWND::default();
                let _ = DestroyWindow(overlay);
            }
        }
    }

    fn pick_at(&mut self, x: i32, y: i32) {
        let (_, rgb) = capture_patch(&self.virtual_rect, self.fallback.as_ref(), x, y);
        let result =
            ColorSamplerResult::picked(self.request_id, srgb_u8_to_rgb(rgb[0], rgb[1], rgb[2]));
        self.finish(result);
    }

    fn cancel(&mut self) {
        self.finish(ColorSamplerResult::cancelled(self.request_id));
    }

    fn update_scale_for_dpi(&mut self, dpi: i32) {
        let (scale, loupe_w, loupe_h) = scale_and_loupe_size_for_dpi(dpi);
        self.scale = scale;
        self.loupe_w = loupe_w;
        self.loupe_h = loupe_h;
    }

    fn move_cursor_to(&mut self, x: i32, y: i32) {
        self.cursor_x = x.clamp(
            self.virtual_rect.x,
            self.virtual_rect.x + self.virtual_rect.w - 1,
        );
        self.cursor_y = y.clamp(
            self.virtual_rect.y,
            self.virtual_rect.y + self.virtual_rect.h - 1,
        );
        self.update_scale_for_dpi(dpi_at_point(self.cursor_x, self.cursor_y));
        if self.loupe_hwnd.is_invalid() {
            return;
        }
        let offset = LOUPE_OFFSET_BASE * self.scale;
        let max_x = self.virtual_rect.x + self.virtual_rect.w - self.loupe_w - offset;
        let max_y = self.virtual_rect.y + self.virtual_rect.h - self.loupe_h - offset;
        let lx =
            if self.cursor_x + offset + self.loupe_w > self.virtual_rect.x + self.virtual_rect.w {
                (self.cursor_x - offset - self.loupe_w).max(self.virtual_rect.x)
            } else {
                self.cursor_x + offset
            }
            .min(max_x.max(self.virtual_rect.x));
        let ly =
            if self.cursor_y + offset + self.loupe_h > self.virtual_rect.y + self.virtual_rect.h {
                (self.cursor_y - offset - self.loupe_h).max(self.virtual_rect.y)
            } else {
                self.cursor_y + offset
            }
            .min(max_y.max(self.virtual_rect.y));

        // SAFETY: Moves and triggers repaint of `loupe_hwnd` on the owning UI thread.
        unsafe {
            let _ = SetWindowPos(
                self.loupe_hwnd,
                Some(HWND_TOPMOST),
                lx,
                ly,
                self.loupe_w,
                self.loupe_h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(Some(self.loupe_hwnd), None, false);
        }
    }

    fn paint_loupe(&self, hwnd: HWND) {
        // SAFETY: Paints double-buffered zoomed pixel grid + swatch + hex label into `loupe_hwnd`.
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if hdc.is_invalid() {
                return;
            }
            let mem_dc = CreateCompatibleDC(Some(hdc));
            let mem_bmp = CreateCompatibleBitmap(hdc, self.loupe_w, self.loupe_h);
            if !mem_dc.is_invalid() && !mem_bmp.is_invalid() {
                let prev_bmp = SelectObject(mem_dc, mem_bmp.into());
                let scale = self.scale;
                let pad = LOUPE_PAD_BASE * scale;
                let cell = LOUPE_CELL_BASE * scale;
                let grid_px = LOUPE_GRID * cell;

                let bg_brush = CreateSolidBrush(rgb_ref(24, 24, 27));
                let border_pen = CreatePen(PS_SOLID, scale, rgb_ref(63, 63, 70));
                let old_brush = SelectObject(mem_dc, bg_brush.into());
                let old_pen = SelectObject(mem_dc, border_pen.into());
                let _ = Rectangle(mem_dc, 0, 0, self.loupe_w, self.loupe_h);

                let (patch, rgb) = capture_patch(
                    &self.virtual_rect,
                    self.fallback.as_ref(),
                    self.cursor_x,
                    self.cursor_y,
                );
                let mut bmi: BITMAPINFO = std::mem::zeroed();
                bmi.bmiHeader = top_down_bmi(LOUPE_GRID, LOUPE_GRID);
                StretchDIBits(
                    mem_dc,
                    pad,
                    pad,
                    grid_px,
                    grid_px,
                    0,
                    0,
                    LOUPE_GRID,
                    LOUPE_GRID,
                    Some(patch.as_ptr().cast()),
                    &bmi,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );

                // subtle grid lines
                let grid_pen = CreatePen(PS_SOLID, 1, rgb_ref(46, 46, 52));
                SelectObject(mem_dc, grid_pen.into());
                for i in 1..LOUPE_GRID {
                    let gx = pad + i * cell;
                    let _ = MoveToEx(mem_dc, gx, pad, None);
                    let _ = LineTo(mem_dc, gx, pad + grid_px);
                    let gy = pad + i * cell;
                    let _ = MoveToEx(mem_dc, pad, gy, None);
                    let _ = LineTo(mem_dc, pad + grid_px, gy);
                }
                let _ = DeleteObject(grid_pen.into());

                // center cell highlight
                let center = LOUPE_GRID / 2;
                let cx0 = pad + center * cell;
                let cy0 = pad + center * cell;
                let null_brush = GetStockObject(NULL_BRUSH);
                SelectObject(mem_dc, null_brush);
                let white_pen = GetStockObject(WHITE_PEN);
                SelectObject(mem_dc, white_pen);
                let _ = Rectangle(mem_dc, cx0, cy0, cx0 + cell, cy0 + cell);
                let black_pen = CreatePen(PS_SOLID, 1, rgb_ref(0, 0, 0));
                SelectObject(mem_dc, black_pen.into());
                let _ = Rectangle(mem_dc, cx0 + 1, cy0 + 1, cx0 + cell - 1, cy0 + cell - 1);
                let _ = DeleteObject(black_pen.into());

                // footer: swatch + hex label
                let footer_top = pad + grid_px + 8 * scale;
                let swatch_size = 18 * scale;
                let swatch_brush = CreateSolidBrush(rgb_ref(rgb[0], rgb[1], rgb[2]));
                let swatch_pen = CreatePen(PS_SOLID, 1, rgb_ref(82, 82, 91));
                SelectObject(mem_dc, swatch_brush.into());
                SelectObject(mem_dc, swatch_pen.into());
                let _ = Ellipse(
                    mem_dc,
                    pad,
                    footer_top,
                    pad + swatch_size,
                    footer_top + swatch_size,
                );
                let _ = DeleteObject(swatch_brush.into());
                let _ = DeleteObject(swatch_pen.into());

                let face = wide("Consolas");
                let font: HFONT = CreateFontW(
                    -(13 * scale),
                    0,
                    0,
                    0,
                    FW_MEDIUM.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    0,
                    PCWSTR(face.as_ptr()),
                );
                let old_font = if !font.is_invalid() {
                    Some(SelectObject(mem_dc, font.into()))
                } else {
                    None
                };
                SetBkMode(mem_dc, TRANSPARENT);
                SetTextColor(mem_dc, rgb_ref(244, 244, 245));
                let hex = hex_rgb_u8(rgb[0], rgb[1], rgb[2]);
                let hex_w: Vec<u16> = hex.encode_utf16().collect();
                let _ = TextOutW(
                    mem_dc,
                    pad + swatch_size + 8 * scale,
                    footer_top + 2 * scale,
                    &hex_w,
                );
                if let Some(old_font) = old_font {
                    SelectObject(mem_dc, old_font);
                    let _ = DeleteObject(font.into());
                }

                SelectObject(mem_dc, old_pen);
                SelectObject(mem_dc, old_brush);
                let _ = DeleteObject(border_pen.into());
                let _ = DeleteObject(bg_brush.into());

                let _ = BitBlt(
                    hdc,
                    0,
                    0,
                    self.loupe_w,
                    self.loupe_h,
                    Some(mem_dc),
                    0,
                    0,
                    SRCCOPY,
                );
                SelectObject(mem_dc, prev_bmp);
            }
            if !mem_bmp.is_invalid() {
                let _ = DeleteObject(mem_bmp.into());
            }
            if !mem_dc.is_invalid() {
                let _ = DeleteDC(mem_dc);
            }
            let _ = EndPaint(hwnd, &ps);
        }
    }
}

#[inline]
fn rgb_ref(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16))
}

fn window_state_mut<'a>(hwnd: HWND) -> Option<&'a mut SamplerWindowState> {
    // SAFETY: `GWLP_USERDATA` points to `SamplerWindowState` allocated on the sampler thread until `WM_DESTROY`.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SamplerWindowState;
    (!ptr.is_null()).then(|| unsafe { &mut *ptr })
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize) };
        return LRESULT(1);
    }

    match msg {
        WM_CREATE => {
            if let Some(state) = window_state_mut(hwnd) {
                state
                    .cancel_state
                    .overlay_hwnd
                    .store(hwnd.0 as isize, Ordering::Release);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if let Some(state) = window_state_mut(hwnd)
                && !state.crosshair_cursor.is_invalid()
            {
                unsafe {
                    SetCursor(Some(state.crosshair_cursor));
                }
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEMOVE => {
            if let Some(state) = window_state_mut(hwnd) {
                let mut pt = POINT { x: 0, y: 0 };
                if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                    state.move_cursor_to(pt.x, pt.y);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if let Some(state) = window_state_mut(hwnd) {
                let mut pt = POINT {
                    x: state.cursor_x,
                    y: state.cursor_y,
                };
                let _ = unsafe { GetCursorPos(&mut pt) };
                state.pick_at(pt.x, pt.y);
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN | WM_KILLFOCUS | WM_CLOSE => {
            if let Some(state) = window_state_mut(hwnd) {
                state.cancel();
            } else {
                let _ = unsafe { DestroyWindow(hwnd) };
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if let Some(state) = window_state_mut(hwnd) {
                let key = wparam.0 as u16;
                let step = if unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0 {
                    10
                } else {
                    1
                };
                match windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(key) {
                    VK_ESCAPE => state.cancel(),
                    VK_RETURN | VK_SPACE => state.pick_at(state.cursor_x, state.cursor_y),
                    VK_LEFT => {
                        let nx = state.cursor_x - step;
                        let _ = unsafe { SetCursorPos(nx, state.cursor_y) };
                        state.move_cursor_to(nx, state.cursor_y);
                    }
                    VK_RIGHT => {
                        let nx = state.cursor_x + step;
                        let _ = unsafe { SetCursorPos(nx, state.cursor_y) };
                        state.move_cursor_to(nx, state.cursor_y);
                    }
                    VK_UP => {
                        let ny = state.cursor_y - step;
                        let _ = unsafe { SetCursorPos(state.cursor_x, ny) };
                        state.move_cursor_to(state.cursor_x, ny);
                    }
                    VK_DOWN => {
                        let ny = state.cursor_y + step;
                        let _ = unsafe { SetCursorPos(state.cursor_x, ny) };
                        state.move_cursor_to(state.cursor_x, ny);
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            if let Some(state) = window_state_mut(hwnd) {
                let dpi = (wparam.0 & 0xffff) as i32;
                state.update_scale_for_dpi(dpi);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Some(state) = window_state_mut(hwnd) {
                state.cancel_state.overlay_hwnd.store(0, Ordering::Release);
                if let Some(done) = take_completion(&state.completion) {
                    done(ColorSamplerResult::cancelled(state.request_id));
                }
            }
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn loupe_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize) };
        return LRESULT(1);
    }

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            if let Some(state) = window_state_mut(hwnd) {
                state.paint_loupe(hwnd);
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_DPICHANGED => {
            if let Some(state) = window_state_mut(hwnd) {
                let dpi = (wparam.0 & 0xffff) as i32;
                state.update_scale_for_dpi(dpi);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn scale_and_loupe_size_for_dpi(dpi: i32) -> (i32, i32, i32) {
    let scale = ((dpi.max(96) + 48) / 96).clamp(1, 3);
    let loupe_w = (LOUPE_PAD_BASE * 2 + LOUPE_GRID * LOUPE_CELL_BASE) * scale;
    let loupe_h = (LOUPE_PAD_BASE * 2 + LOUPE_GRID * LOUPE_CELL_BASE + LOUPE_FOOTER_BASE) * scale;
    (scale, loupe_w, loupe_h)
}

fn dpi_at_point(x: i32, y: i32) -> i32 {
    // SAFETY: Queries effective DPI of the monitor containing `(x, y)`, falling back to the screen DC DPI.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        if !monitor.is_invalid() {
            let mut dpi_x: u32 = 0;
            let mut dpi_y: u32 = 0;
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
                && dpi_x > 0
            {
                return (dpi_x as i32).max(96);
            }
        }
        let dc = GetDC(None);
        let d = if dc.is_invalid() {
            96
        } else {
            let v = GetDeviceCaps(Some(dc), LOGPIXELSX);
            ReleaseDC(None, dc);
            v
        };
        d.max(96)
    }
}

fn validate_owner_window(window: Option<&dyn HasWindowHandle>) -> Result<(), ColorSamplerError> {
    let Some(window) = window else {
        return Ok(());
    };
    let handle = window
        .window_handle()
        .map_err(|_| ColorSamplerError::InvalidWindow)?;
    match handle.as_raw() {
        RawWindowHandle::Win32(raw) if raw.hwnd.get() != 0 => Ok(()),
        _ => Err(ColorSamplerError::InvalidWindow),
    }
}

fn run_sampler(request_id: u64, cancel_state: Arc<CancelState>, completion: SharedCompletion) {
    if cancel_state.cancelled.load(Ordering::Acquire) {
        if let Some(done) = take_completion(&completion) {
            done(ColorSamplerResult::cancelled(request_id));
        }
        return;
    }

    // SAFETY: Configures per-monitor V2 DPI awareness for this worker thread before reading metrics or creating HWNDs.
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
    if vw <= 0 || vh <= 0 {
        if let Some(done) = take_completion(&completion) {
            done(ColorSamplerResult::failed(
                request_id,
                ColorSamplerError::Platform("empty virtual screen bounds".into()),
            ));
        }
        return;
    }
    let virtual_rect = VirtualRect {
        x: vx,
        y: vy,
        w: vw,
        h: vh,
    };

    let mut pt = POINT {
        x: vx + vw / 2,
        y: vy + vh / 2,
    };
    let _ = unsafe { GetCursorPos(&mut pt) };

    let (scale, loupe_w, loupe_h) = scale_and_loupe_size_for_dpi(dpi_at_point(pt.x, pt.y));

    let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None) }
        .map(Into::into)
        .unwrap_or_default();
    let seq = CLASS_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let (overlay_name, loupe_name) = class_names(request_id, seq);
    let overlay_class = wide(&overlay_name);
    let loupe_class = wide(&loupe_name);
    let crosshair = unsafe { LoadCursorW(None, IDC_CROSS) }.unwrap_or_default();

    let mut state = Box::new(SamplerWindowState {
        request_id,
        virtual_rect,
        fallback: None,
        cancel_state: Arc::clone(&cancel_state),
        overlay_hwnd: HWND::default(),
        loupe_hwnd: HWND::default(),
        scale,
        loupe_w,
        loupe_h,
        cursor_x: pt.x,
        cursor_y: pt.y,
        crosshair_cursor: crosshair,
        completion,
    });

    // SAFETY: Registers temporary window classes on this worker thread, runs a modal loop, and unregisters before returning.
    unsafe {
        let mut wc_overlay: WNDCLASSEXW = std::mem::zeroed();
        wc_overlay.cbSize = size_of::<WNDCLASSEXW>() as u32;
        wc_overlay.lpfnWndProc = Some(overlay_wnd_proc);
        wc_overlay.hInstance = hinstance;
        wc_overlay.hCursor = crosshair;
        wc_overlay.hbrBackground = HBRUSH(GetStockObject(BLACK_BRUSH).0);
        wc_overlay.lpszClassName = PCWSTR(overlay_class.as_ptr());
        if RegisterClassExW(&wc_overlay) == 0 {
            if let Some(done) = take_completion(&state.completion) {
                done(ColorSamplerResult::failed(
                    request_id,
                    ColorSamplerError::Platform("failed to register overlay class".into()),
                ));
            }
            return;
        }

        let mut wc_loupe: WNDCLASSEXW = std::mem::zeroed();
        wc_loupe.cbSize = size_of::<WNDCLASSEXW>() as u32;
        wc_loupe.lpfnWndProc = Some(loupe_wnd_proc);
        wc_loupe.hInstance = hinstance;
        wc_loupe.lpszClassName = PCWSTR(loupe_class.as_ptr());
        let loupe_registered = RegisterClassExW(&wc_loupe) != 0;

        let state_ptr: *mut SamplerWindowState = &mut *state;
        let overlay = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            PCWSTR(overlay_class.as_ptr()),
            None,
            WS_POPUP,
            state.virtual_rect.x,
            state.virtual_rect.y,
            state.virtual_rect.w,
            state.virtual_rect.h,
            None,
            None,
            Some(hinstance),
            Some(state_ptr.cast()),
        );
        let Ok(overlay) = overlay else {
            let _ = UnregisterClassW(PCWSTR(overlay_class.as_ptr()), Some(hinstance));
            if loupe_registered {
                let _ = UnregisterClassW(PCWSTR(loupe_class.as_ptr()), Some(hinstance));
            }
            if let Some(done) = take_completion(&state.completion) {
                done(ColorSamplerResult::failed(
                    request_id,
                    ColorSamplerError::Platform("failed to create overlay window".into()),
                ));
            }
            return;
        };
        state.overlay_hwnd = overlay;
        let _ = SetLayeredWindowAttributes(overlay, COLORREF(0), 1, LWA_ALPHA);

        let excluded_overlay = SetWindowDisplayAffinity(overlay, WDA_EXCLUDEFROMCAPTURE).is_ok();
        let mut excluded_loupe = true;
        if loupe_registered {
            if let Ok(loupe) = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                PCWSTR(loupe_class.as_ptr()),
                None,
                WS_POPUP,
                0,
                0,
                state.loupe_w,
                state.loupe_h,
                Some(overlay),
                None,
                Some(hinstance),
                Some(state_ptr.cast()),
            ) {
                excluded_loupe = SetWindowDisplayAffinity(loupe, WDA_EXCLUDEFROMCAPTURE).is_ok();
                state.loupe_hwnd = loupe;
            }
        }
        // Defer virtual-screen snapshot until `WDA_EXCLUDEFROMCAPTURE` is unavailable, while both
        // temporary sampler windows are still hidden prior to `ShowWindow`.
        if !excluded_overlay || !excluded_loupe {
            state.fallback = ScreenBuffer::capture(state.virtual_rect);
        }

        let _ = ShowWindow(overlay, SW_SHOW);
        let _ = SetForegroundWindow(overlay);
        SetCapture(overlay);
        if !state.loupe_hwnd.is_invalid() {
            state.move_cursor_to(pt.x, pt.y);
            let _ = ShowWindow(state.loupe_hwnd, SW_SHOWNA);
        }

        if cancel_state.cancelled.load(Ordering::Acquire) {
            state.cancel();
        } else {
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        if !state.loupe_hwnd.is_invalid() {
            let _ = DestroyWindow(state.loupe_hwnd);
            state.loupe_hwnd = HWND::default();
        }
        if !state.overlay_hwnd.is_invalid() {
            let _ = DestroyWindow(state.overlay_hwnd);
            state.overlay_hwnd = HWND::default();
        }
        if loupe_registered {
            let _ = UnregisterClassW(PCWSTR(loupe_class.as_ptr()), Some(hinstance));
        }
        let _ = UnregisterClassW(PCWSTR(overlay_class.as_ptr()), Some(hinstance));
    }
}

pub(crate) fn pick_screen_color<F>(
    window: Option<&dyn HasWindowHandle>,
    request_id: u64,
    completion: F,
) -> Result<ColorSamplerHandle, ColorSamplerError>
where
    F: FnOnce(ColorSamplerResult) + Send + 'static,
{
    validate_owner_window(window)?;
    let cancel_state = Arc::new(CancelState {
        cancelled: AtomicBool::new(false),
        overlay_hwnd: AtomicIsize::new(0),
    });
    let shared_completion: SharedCompletion = Arc::new(Mutex::new(Some(Box::new(completion))));
    let worker_completion = Arc::clone(&shared_completion);
    let thread_cancel = Arc::clone(&cancel_state);
    let handle_cancel = Arc::clone(&cancel_state);

    std::thread::Builder::new()
        .name("nana-color-sampler".into())
        .spawn(move || {
            let panic_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_sampler(request_id, thread_cancel, worker_completion);
            }));
            if let Some(done) = take_completion(&shared_completion) {
                let result = match panic_res {
                    Ok(()) => ColorSamplerResult::cancelled(request_id),
                    Err(_) => ColorSamplerResult::failed(
                        request_id,
                        ColorSamplerError::Platform("color sampler worker panicked".into()),
                    ),
                };
                done(result);
            }
        })
        .map(|_| ColorSamplerHandle::new(move || handle_cancel.cancel()))
        .map_err(|error| ColorSamplerError::Platform(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_names_include_unique_sequence_for_same_request_id() {
        let seq1 = CLASS_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let seq2 = CLASS_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        assert_ne!(seq1, seq2);
        assert_ne!(class_names(42, seq1), class_names(42, seq2));
    }

    #[test]
    fn shared_completion_runs_at_most_once() {
        let count = Arc::new(AtomicU64::new(0));
        let count_cb = Arc::clone(&count);
        let slot: SharedCompletion = Arc::new(Mutex::new(Some(Box::new(move |_| {
            count_cb.fetch_add(1, Ordering::SeqCst);
        }))));
        let first = take_completion(&slot).expect("first take");
        first(ColorSamplerResult::cancelled(1));
        assert!(take_completion(&slot).is_none());
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn loupe_scale_and_dimensions_track_per_monitor_dpi() {
        let (s1, w1, h1) = scale_and_loupe_size_for_dpi(96);
        let (s2, w2, h2) = scale_and_loupe_size_for_dpi(192);
        let (s3, w3, h3) = scale_and_loupe_size_for_dpi(288);
        let (s_clamped, w_clamped, h_clamped) = scale_and_loupe_size_for_dpi(480);
        assert_eq!((s1, s2, s3, s_clamped), (1, 2, 3, 3));
        assert_eq!((w2, h2), (w1 * 2, h1 * 2));
        assert_eq!((w3, h3), (w1 * 3, h1 * 3));
        assert_eq!((w_clamped, h_clamped), (w3, h3));
    }
}
