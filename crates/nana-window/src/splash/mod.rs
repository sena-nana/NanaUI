//! Early Splash (Issue #225): an embedded logo, and at most one animation
//! preset the platform compositor runs by itself, shown on the application's
//! own window before the GPU device and the Nana runtime exist.
//!
//! This is deliberately not a UI: no text, no layout, no input, no per-frame
//! callback. The host owns one [`NativeSplash`] per startup and removes it once
//! the application's first requested frame is on the compositor; every layer,
//! visual, device and hook it created goes with it.
//!
//! | Platform | Surface | Animation | Handoff |
//! |---|---|---|---|
//! | macOS | an independent borderless `NSWindow` containing a `CALayer` | `CABasicAnimation`, run by the render server | [`SplashHandoff::SameTransaction`] |
//! | Windows | an independent topmost popup with a DirectComposition visual | `IDCompositionAnimation`, run by DWM | [`SplashHandoff::AfterCompositorFlush`] |
//! | everything else | none | — | — |

use raw_window_handle::HasWindowHandle;

use crate::material::FallbackColor;
pub use nana_ui_platform::{
    LogoInfo, MAX_LOGO_DECODED_BYTES, MAX_LOGO_EDGE, MAX_LOGO_ENCODED_BYTES, SplashAnimation,
    SplashAnimationOutcome, SplashBackground, SplashFailure, SplashLogo, SplashLogoError,
    SplashLogoSource, SplashOutcome, SplashPackageError, SplashSkip, SplashSpec,
    SplashStaticReason, SplashWork,
};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

/// Checks a logo's PNG signature and header against the limits without
/// decoding any pixels.
pub fn validate_logo(png: &[u8]) -> Result<LogoInfo, SplashLogoError> {
    validate_png(png)
}

fn validate_png(bytes: &[u8]) -> Result<LogoInfo, SplashLogoError> {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
    if bytes.len() > MAX_LOGO_ENCODED_BYTES {
        return Err(SplashLogoError::TooLarge { bytes: bytes.len() });
    }
    // Signature, then the IHDR chunk: length, type, width, height.
    if bytes.len() < 24 || bytes[..8] != SIGNATURE || &bytes[12..16] != b"IHDR" {
        return Err(SplashLogoError::NotPng);
    }
    let word =
        |at: usize| u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let (width, height) = (word(16), word(20));
    if width == 0 || height == 0 {
        return Err(SplashLogoError::ZeroSize);
    }
    if width > MAX_LOGO_EDGE || height > MAX_LOGO_EDGE {
        return Err(SplashLogoError::EdgeTooLong { width, height });
    }
    let decoded = width as usize * height as usize * 4;
    if decoded > MAX_LOGO_DECODED_BYTES {
        return Err(SplashLogoError::DecodedTooLarge { bytes: decoded });
    }
    Ok(LogoInfo { width, height })
}

/// Decodes a logo that passed [`validate_png`] into premultiplied BGRA rows,
/// for compositors that take pixels rather than an encoded image.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn decode_premultiplied_bgra(
    bytes: &[u8],
    info: LogoInfo,
) -> Result<Vec<u8>, SplashLogoError> {
    let decode = |error: png::DecodingError| SplashLogoError::Decode(error.to_string());
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    // The header was checked; this bounds what a lying body can allocate.
    decoder.set_limits(png::Limits {
        bytes: MAX_LOGO_DECODED_BYTES * 2,
    });
    let mut reader = decoder.read_info().map_err(decode)?;
    let size = reader
        .output_buffer_size()
        .ok_or(SplashLogoError::DecodedTooLarge { bytes: usize::MAX })?;
    let mut raw = vec![0; size];
    let frame = reader.next_frame(&mut raw).map_err(decode)?;
    if (frame.width, frame.height) != (info.width, info.height) {
        return Err(SplashLogoError::Decode(
            "frame size differs from the header".into(),
        ));
    }
    let channels = match frame.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => {
            return Err(SplashLogoError::Decode("palette was not expanded".into()));
        }
    };
    let (width, height) = (frame.width as usize, frame.height as usize);
    let mut out = Vec::with_capacity(width * height * 4);
    for row in raw.chunks(frame.line_size).take(height) {
        for pixel in row.chunks_exact(channels).take(width) {
            let (r, g, b, a) = match channels {
                1 => (pixel[0], pixel[0], pixel[0], 255),
                2 => (pixel[0], pixel[0], pixel[0], pixel[1]),
                3 => (pixel[0], pixel[1], pixel[2], 255),
                _ => (pixel[0], pixel[1], pixel[2], pixel[3]),
            };
            let premultiply = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
            out.extend_from_slice(&[premultiply(b), premultiply(g), premultiply(r), a]);
        }
    }
    Ok(out)
}

/// How a splash leaves the screen without uncovering an empty window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplashHandoff {
    /// Present the target frame with the window's Metal layer in transaction
    /// mode, then [`NativeSplash::remove`] before the turn ends. The drawable
    /// and the layer removal share the turn's Core Animation commit; the
    /// splash window's `orderOut` is a separate window-server change.
    SameTransaction,
    /// Present the target frame, wait until its GPU work has completed, then
    /// [`NativeSplash::remove`], which waits for one compositor pass (so the
    /// presented buffer has been latched) before removing the visual.
    AfterCompositorFlush,
}

/// The rendering resources a splash needs, made off the thread that shows
/// it. On Windows that is a D3D11 device, whose driver load takes hundreds
/// of milliseconds on a cold start; made on the event thread, it blocks that
/// thread for as long. Other platforms need nothing and are ready at once.
#[derive(Clone)]
pub struct SplashRenderer {
    #[cfg(target_os = "windows")]
    device: platform::RenderDevice,
}

/// A [`SplashRenderer`] being made.
pub struct PendingSplashRenderer {
    /// `None` once the result was handed over.
    #[cfg(target_os = "windows")]
    receiver: Option<std::sync::mpsc::Receiver<Result<SplashRenderer, SplashFailure>>>,
    #[cfg(not(target_os = "windows"))]
    ready: Option<SplashRenderer>,
}

impl SplashRenderer {
    /// Starts making the renderer on a thread of its own. `ready` is called
    /// from that thread once [`PendingSplashRenderer::try_take`] has a
    /// result; it must only wake the caller's event loop. Where nothing has
    /// to be made, the result is there at once and `ready` is not called.
    pub fn prepare(ready: impl FnOnce() + Send + 'static) -> PendingSplashRenderer {
        #[cfg(target_os = "windows")]
        {
            let (sender, receiver) = std::sync::mpsc::channel();
            let failed = sender.clone();
            let spawned = std::thread::Builder::new()
                .name("nana-splash-device".into())
                .spawn(move || {
                    let made = platform::RenderDevice::create().map(|device| Self { device });
                    let _ = sender.send(made);
                    ready();
                });
            if let Err(error) = spawned {
                let _ = failed.send(Err(SplashFailure::Native(error.to_string())));
            }
            PendingSplashRenderer {
                receiver: Some(receiver),
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            drop(ready);
            PendingSplashRenderer {
                ready: Some(Self {}),
            }
        }
    }
}

impl PendingSplashRenderer {
    /// The renderer, or why it could not be made, once there is a result.
    /// Returns it once.
    pub fn try_take(&mut self) -> Option<Result<SplashRenderer, SplashFailure>> {
        #[cfg(target_os = "windows")]
        {
            let made = match self.receiver.as_ref()?.try_recv() {
                Ok(made) => made,
                Err(std::sync::mpsc::TryRecvError::Empty) => return None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(SplashFailure::Native(
                    "the splash device thread stopped".into(),
                )),
            };
            self.receiver = None;
            Some(made)
        }
        #[cfg(not(target_os = "windows"))]
        {
            self.ready.take().map(Ok)
        }
    }
}

/// The one owner of every native object an Early Splash creates. Dropping it
/// removes and releases all of them.
pub struct NativeSplash {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    inner: Option<platform::Splash>,
    work: SplashWork,
}

#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(target_os = "windows")]
use windows as platform;

impl NativeSplash {
    /// Whether this platform can show a splash at all.
    pub const fn platform_supported() -> bool {
        cfg!(any(target_os = "macos", target_os = "windows"))
    }

    /// Creates a small native splash centred on `window`. Call before the
    /// primary window is first shown, on the thread that owns it. The splash
    /// hit area is exactly its own scaled `spec.logo_size` rectangle.
    ///
    /// `png` is the logo `spec.logo` names, as the host resolved it; it is
    /// copied or decoded here and not kept. `system_background` is what
    /// [`SplashBackground::System`] resolves to; `reduced_motion` turns every
    /// preset into a still logo.
    pub fn show<W: HasWindowHandle + ?Sized>(
        window: &W,
        spec: &SplashSpec,
        png: &[u8],
        system_background: FallbackColor,
        reduced_motion: bool,
    ) -> (Option<Self>, SplashOutcome) {
        Self::show_inner(window, None, spec, png, system_background, reduced_motion)
    }

    /// [`Self::show`] with rendering resources made beforehand
    /// ([`SplashRenderer::prepare`]), so this call does not make them.
    pub fn show_with<W: HasWindowHandle + ?Sized>(
        window: &W,
        renderer: &SplashRenderer,
        spec: &SplashSpec,
        png: &[u8],
        system_background: FallbackColor,
        reduced_motion: bool,
    ) -> (Option<Self>, SplashOutcome) {
        Self::show_inner(
            window,
            Some(renderer),
            spec,
            png,
            system_background,
            reduced_motion,
        )
    }

    fn show_inner<W: HasWindowHandle + ?Sized>(
        window: &W,
        renderer: Option<&SplashRenderer>,
        spec: &SplashSpec,
        png: &[u8],
        system_background: FallbackColor,
        reduced_motion: bool,
    ) -> (Option<Self>, SplashOutcome) {
        let info = match validate_png(png) {
            Ok(info) => info,
            Err(error) => return (None, SplashOutcome::Failed(SplashFailure::Logo(error))),
        };
        let background = match spec.background {
            SplashBackground::System => Some(system_background),
            SplashBackground::Color(color) => Some(color),
            SplashBackground::Transparent => None,
        };
        let animation = if reduced_motion {
            SplashAnimation::None
        } else {
            spec.animation
        };
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            let request = platform::Request {
                png,
                info,
                logo_size: spec.clamped_logo_size(),
                background,
                animation,
            };
            let mut work = SplashWork::default();
            #[cfg(target_os = "windows")]
            let shown = platform::Splash::show(
                window,
                &request,
                renderer.map(|renderer| &renderer.device),
                &mut work,
            );
            #[cfg(target_os = "macos")]
            let shown = {
                let _ = renderer;
                platform::Splash::show(window, &request, &mut work)
            };
            match shown {
                Ok((splash, animated)) => {
                    let outcome = animation_outcome(spec.animation, reduced_motion, animated);
                    work.live_resources = splash.live_resources();
                    (
                        Some(Self {
                            inner: Some(splash),
                            work,
                        }),
                        SplashOutcome::Shown { animation: outcome },
                    )
                }
                Err(failure) => (None, SplashOutcome::Failed(failure)),
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = (window, renderer, png, info, background, animation);
            (
                None,
                SplashOutcome::Skipped(SplashSkip::PlatformUnsupported),
            )
        }
    }

    /// The window moved to a display with another backing scale. macOS
    /// re-renders the logo's layer contents for it; Windows follows
    /// `WM_DPICHANGED` by itself.
    pub fn set_scale_factor(&mut self, scale: f64) {
        #[cfg(target_os = "macos")]
        if let Some(splash) = self.inner.as_ref()
            && scale.is_finite()
            && scale > 0.0
        {
            splash.set_scale_factor(scale, &mut self.work);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = scale;
    }

    pub const fn handoff(&self) -> SplashHandoff {
        if cfg!(target_os = "windows") {
            SplashHandoff::AfterCompositorFlush
        } else {
            SplashHandoff::SameTransaction
        }
    }

    /// Takes the splash off the window as the handoff and releases everything
    /// it created. See [`SplashHandoff`] for when this is safe to call.
    pub fn remove(mut self) -> SplashWork {
        self.release(true);
        self.work
    }

    /// Takes the splash off without waiting for the compositor — for a window
    /// that is closing, where there is no frame to wait for. Dropping a
    /// splash does the same.
    pub fn discard(mut self) -> SplashWork {
        self.release(false);
        self.work
    }

    pub const fn work(&self) -> SplashWork {
        self.work
    }

    fn release(&mut self, handoff: bool) {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if let Some(splash) = self.inner.take() {
            splash.remove(&mut self.work, handoff);
            self.work.live_resources = 0;
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let _ = handoff;
    }
}

impl Drop for NativeSplash {
    fn drop(&mut self) {
        self.release(false);
    }
}

impl std::fmt::Debug for NativeSplash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeSplash")
            .field("work", &self.work)
            .finish_non_exhaustive()
    }
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
fn animation_outcome(
    requested: SplashAnimation,
    reduced_motion: bool,
    animated: bool,
) -> SplashAnimationOutcome {
    if requested == SplashAnimation::None {
        return SplashAnimationOutcome::Static {
            requested,
            reason: None,
        };
    }
    if reduced_motion {
        return SplashAnimationOutcome::Static {
            requested,
            reason: Some(SplashStaticReason::ReducedMotion),
        };
    }
    if animated {
        SplashAnimationOutcome::Applied(requested)
    } else {
        SplashAnimationOutcome::Static {
            requested,
            reason: Some(SplashStaticReason::NativeAnimationFailed),
        }
    }
}

/// Logo box inside a window's client area, in the same units as `client`:
/// centred, aspect-fit into `logo_box`, never larger than the client itself.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn fit_logo(
    client: (f64, f64),
    logo_box: (f64, f64),
    image: (u32, u32),
) -> (f64, f64, f64, f64) {
    let (image_w, image_h) = (f64::from(image.0.max(1)), f64::from(image.1.max(1)));
    let box_w = logo_box.0.min(client.0.max(0.0));
    let box_h = logo_box.1.min(client.1.max(0.0));
    let scale = (box_w / image_w).min(box_h / image_h).max(0.0);
    let (width, height) = (image_w * scale, image_h * scale);
    (
        (client.0 - width) / 2.0,
        (client.1 - height) / 2.0,
        width,
        height,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_header(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
        bytes
    }

    #[test]
    fn header_is_read_without_decoding() {
        assert_eq!(
            validate_png(&png_header(256, 128)),
            Ok(LogoInfo {
                width: 256,
                height: 128
            })
        );
    }

    #[test]
    fn limits_reject_before_any_pixel_is_touched() {
        assert_eq!(validate_png(b"GIF89a"), Err(SplashLogoError::NotPng));
        assert_eq!(
            validate_png(&png_header(0, 4)),
            Err(SplashLogoError::ZeroSize)
        );
        assert_eq!(
            validate_png(&png_header(MAX_LOGO_EDGE + 1, 4)),
            Err(SplashLogoError::EdgeTooLong {
                width: MAX_LOGO_EDGE + 1,
                height: 4
            })
        );
        let mut huge = png_header(4, 4);
        huge.resize(MAX_LOGO_ENCODED_BYTES + 1, 0);
        assert_eq!(
            validate_png(&huge),
            Err(SplashLogoError::TooLarge {
                bytes: MAX_LOGO_ENCODED_BYTES + 1
            })
        );
    }

    #[test]
    fn the_edge_limit_keeps_decoded_pixels_inside_the_byte_limit() {
        // 1024² RGBA is exactly 4 MiB, so the edge check is what binds.
        assert_eq!(
            MAX_LOGO_EDGE as usize * MAX_LOGO_EDGE as usize * 4,
            MAX_LOGO_DECODED_BYTES
        );
        assert!(validate_png(&png_header(MAX_LOGO_EDGE, MAX_LOGO_EDGE)).is_ok());
    }

    #[test]
    fn reduced_motion_and_failures_report_a_still_logo_with_the_reason() {
        use SplashAnimation::*;
        assert_eq!(
            animation_outcome(Rotate, false, true),
            SplashAnimationOutcome::Applied(Rotate)
        );
        assert_eq!(
            animation_outcome(Rotate, true, false),
            SplashAnimationOutcome::Static {
                requested: Rotate,
                reason: Some(SplashStaticReason::ReducedMotion)
            }
        );
        assert_eq!(
            animation_outcome(Pulse, false, false),
            SplashAnimationOutcome::Static {
                requested: Pulse,
                reason: Some(SplashStaticReason::NativeAnimationFailed)
            }
        );
        assert_eq!(
            animation_outcome(None, false, false),
            SplashAnimationOutcome::Static {
                requested: None,
                reason: Option::None
            }
        );
    }

    #[test]
    fn decoding_premultiplies_into_bgra() {
        let mut encoded = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut encoded, 2, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer
                .write_image_data(&[255, 0, 0, 255, 0, 255, 0, 128])
                .unwrap();
        }
        let info = validate_png(&encoded).unwrap();
        assert_eq!(
            decode_premultiplied_bgra(&encoded, info).unwrap(),
            vec![0, 0, 255, 255, 0, 128, 0, 128]
        );
    }

    #[test]
    fn logo_is_centred_and_aspect_fit_into_its_box_and_the_client() {
        assert_eq!(
            fit_logo((400.0, 300.0), (100.0, 100.0), (200, 100)),
            (150.0, 125.0, 100.0, 50.0)
        );
        // A client smaller than the box shrinks the logo instead of clipping it.
        assert_eq!(
            fit_logo((50.0, 50.0), (100.0, 100.0), (10, 10)),
            (0.0, 0.0, 50.0, 50.0)
        );
    }

    /// The renderer is made off the calling thread and handed over once:
    /// `ready` fires after the result is there, and nothing is waited for.
    #[test]
    fn a_prepared_renderer_arrives_once_and_wakes_its_caller() {
        let (woke, woken) = std::sync::mpsc::channel();
        let mut pending = SplashRenderer::prepare(move || {
            let _ = woke.send(());
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        let made = loop {
            if let Some(made) = pending.try_take() {
                break made;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the renderer never arrived"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        // A machine without a GPU still gets WARP; a failure is reported,
        // not waited on.
        if cfg!(target_os = "windows") {
            assert!(made.is_ok(), "{:?}", made.err());
            woken
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("the caller is woken");
        } else {
            assert!(made.is_ok());
        }
        assert!(
            pending.try_take().is_none(),
            "the result is handed over once"
        );
    }
}
