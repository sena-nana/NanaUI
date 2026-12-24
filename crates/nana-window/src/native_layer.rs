//! macOS host-only Core Animation tree for native content below NanaUI.
//!
//! wgpu adds the UI's `CAMetalLayer` as a sublayer of the window view's own
//! layer. Native visuals live in a sibling root layer kept underneath it, so
//! the window server composes them with the UI and no UI frame is needed when
//! only their content changes. Every edit runs in a transaction without
//! implicit animations; Core Animation publishes it with the run loop's
//! transaction, so there is nothing to commit and a settled tree costs
//! nothing.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::fmt;
use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::NSView;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_quartz_core::{CALayer, CAMetalLayer, CATransaction};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// A rectangle in physical client-area pixels, origin at the top left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MacosLayerRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl MacosLayerRect {
    fn valid(self) -> bool {
        [
            self.x,
            self.y,
            self.width,
            self.height,
            self.x + self.width,
            self.y + self.height,
        ]
        .into_iter()
        .all(f32::is_finite)
            && self.width >= 0.0
            && self.height >= 0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacosLayerError {
    /// Not an AppKit window, or not on the main thread.
    WindowHandle,
    /// The view draws into a Metal layer of its own: a sublayer could only
    /// cover the UI.
    UiOwnsViewLayer,
    InvalidGeometry,
    Removed,
}

impl fmt::Display for MacosLayerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::WindowHandle => "native layers require an AppKit window on the main thread",
            Self::UiOwnsViewLayer => "the window view has no layer below the UI surface",
            Self::InvalidGeometry => "native layer geometry must be finite with a nonnegative size",
            Self::Removed => "the native layer has been removed",
        })
    }
}

impl std::error::Error for MacosLayerError {}

fn without_animation(edit: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    edit();
    CATransaction::commit();
}

struct LayerTree {
    root: Retained<CALayer>,
    mutations: Cell<usize>,
    /// Keeps the native window, and with it the view's layer, alive.
    _window: Box<dyn std::any::Any>,
}

impl LayerTree {
    fn edit(&self, edit: impl FnOnce()) {
        without_animation(edit);
        self.mutations.set(self.mutations.get().saturating_add(1));
    }
}

impl Drop for LayerTree {
    fn drop(&mut self) {
        without_animation(|| self.root.removeFromSuperlayer());
    }
}

/// One window's native layers, permanently below its UI surface.
///
/// This is what a `RuntimeProgram` native-content callback receives on macOS.
#[derive(Clone)]
pub struct MacosLayerTree {
    tree: Rc<LayerTree>,
}

impl MacosLayerTree {
    /// Main thread only.
    pub fn new<W>(window: W) -> Result<Self, MacosLayerError>
    where
        W: HasWindowHandle + 'static,
    {
        MainThreadMarker::new().ok_or(MacosLayerError::WindowHandle)?;
        let view_layer = {
            let handle = window
                .window_handle()
                .map_err(|_| MacosLayerError::WindowHandle)?;
            let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
                return Err(MacosLayerError::WindowHandle);
            };
            // SAFETY: the AppKit handle's ns_view is a live NSView owned by
            // this window, and this is the main thread.
            let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
            view.layer().ok_or(MacosLayerError::WindowHandle)?
        };
        if view_layer.downcast_ref::<CAMetalLayer>().is_some() {
            return Err(MacosLayerError::UiOwnsViewLayer);
        }
        let root = CALayer::new();
        without_animation(|| {
            // The view's layer follows its flippedness; this tree always
            // counts from the top left, whichever way that is.
            root.setGeometryFlipped(!view_layer.contentsAreFlipped());
            root.setFrame(view_layer.bounds());
            root.setAutoresizingMask(
                objc2_quartz_core::CAAutoresizingMask::LayerWidthSizable
                    | objc2_quartz_core::CAAutoresizingMask::LayerHeightSizable,
            );
            view_layer.insertSublayer_atIndex(&root, 0);
        });
        Ok(Self {
            tree: Rc::new(LayerTree {
                root,
                mutations: Cell::new(0),
                _window: Box::new(window),
            }),
        })
    }

    /// Edits made to this tree since it was created.
    pub fn mutations(&self) -> usize {
        self.tree.mutations.get()
    }

    /// Creates a Metal layer above the existing ones. It starts hidden.
    pub fn create_native_visual(&self) -> Result<MacosNativeVisual, MacosLayerError> {
        let clip = CALayer::new();
        let content = CAMetalLayer::new();
        self.tree.edit(|| {
            clip.setMasksToBounds(true);
            clip.setHidden(true);
            clip.addSublayer(&content);
            self.tree.root.addSublayer(&clip);
        });
        Ok(MacosNativeVisual {
            inner: Rc::new(NativeVisual {
                tree: Rc::clone(&self.tree),
                clip,
                content,
                state: RefCell::new(VisualState::default()),
            }),
        })
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Placement {
    bounds: MacosLayerRect,
    clip: Option<MacosLayerRect>,
    corner_radius: f32,
    scale: f32,
}

#[derive(Default)]
struct VisualState {
    placement: Placement,
    visible: bool,
    removed: bool,
}

struct NativeVisual {
    tree: Rc<LayerTree>,
    clip: Retained<CALayer>,
    content: Retained<CAMetalLayer>,
    state: RefCell<VisualState>,
}

impl Drop for NativeVisual {
    fn drop(&mut self) {
        if !self.state.get_mut().removed {
            self.tree.edit(|| self.clip.removeFromSuperlayer());
        }
    }
}

/// Clones share one Metal layer; dropping the last handle removes it.
/// Main thread only: a producer thread draws through the surface made from
/// it.
#[derive(Clone)]
pub struct MacosNativeVisual {
    inner: Rc<NativeVisual>,
}

impl MacosNativeVisual {
    /// Borrowed `CAMetalLayer` pointer.
    pub fn as_raw(&self) -> *mut c_void {
        Retained::as_ptr(&self.inner.content).cast_mut().cast()
    }

    /// Bounds and clip in physical client-area pixels; the clip is
    /// intersected with the bounds. `scale` is the window's backing scale.
    pub fn set_geometry(
        &self,
        bounds: MacosLayerRect,
        clip: Option<MacosLayerRect>,
        scale: f32,
    ) -> Result<(), MacosLayerError> {
        if !bounds.valid()
            || clip.is_some_and(|clip| !clip.valid())
            || !scale.is_finite()
            || scale <= 0.0
        {
            return Err(MacosLayerError::InvalidGeometry);
        }
        self.place(|placement| {
            placement.bounds = bounds;
            placement.clip = clip;
            placement.scale = scale;
        })
    }

    /// Rounds the visible rectangle by `radius` physical pixels.
    pub fn set_corner_radius(&self, radius: f32) -> Result<(), MacosLayerError> {
        if !radius.is_finite() || radius < 0.0 {
            return Err(MacosLayerError::InvalidGeometry);
        }
        self.place(|placement| placement.corner_radius = radius)
    }

    pub fn set_visible(&self, visible: bool) -> Result<(), MacosLayerError> {
        let mut state = self.inner.state.borrow_mut();
        if state.removed {
            return Err(MacosLayerError::Removed);
        }
        if state.visible != visible {
            state.visible = visible;
            self.inner.tree.edit(|| self.inner.clip.setHidden(!visible));
        }
        Ok(())
    }

    /// Takes the layer out of the window. Idempotent.
    pub fn remove(&self) -> Result<(), MacosLayerError> {
        let mut state = self.inner.state.borrow_mut();
        if !state.removed {
            state.removed = true;
            self.inner
                .tree
                .edit(|| self.inner.clip.removeFromSuperlayer());
        }
        Ok(())
    }

    fn place(&self, change: impl FnOnce(&mut Placement)) -> Result<(), MacosLayerError> {
        let mut state = self.inner.state.borrow_mut();
        if state.removed {
            return Err(MacosLayerError::Removed);
        }
        let mut next = state.placement;
        change(&mut next);
        if next == state.placement {
            return Ok(());
        }
        state.placement = next;
        if next.scale <= 0.0 {
            // A radius set before the geometry waits for the scale.
            return Ok(());
        }
        let (visible, content) = layer_frames(next);
        let scale = f64::from(next.scale);
        let radius = (f64::from(next.corner_radius) / scale)
            .min(visible.size.width.min(visible.size.height) * 0.5);
        self.inner.tree.edit(|| {
            self.inner.clip.setFrame(visible);
            self.inner.clip.setCornerRadius(radius);
            self.inner.content.setContentsScale(scale);
            self.inner.content.setFrame(content);
        });
        Ok(())
    }
}

/// The clip layer's frame in the window and the content's frame inside it, in
/// points.
fn layer_frames(placement: Placement) -> (CGRect, CGRect) {
    let Placement {
        bounds,
        clip,
        scale,
        ..
    } = placement;
    let clip = clip.unwrap_or(bounds);
    let left = clip.x.clamp(bounds.x, bounds.x + bounds.width);
    let top = clip.y.clamp(bounds.y, bounds.y + bounds.height);
    let right = (clip.x + clip.width).clamp(left, bounds.x + bounds.width);
    let bottom = (clip.y + clip.height).clamp(top, bounds.y + bounds.height);
    let point = |value: f32| f64::from(value) / f64::from(scale);
    let rect = |x, y, width, height| {
        CGRect::new(
            CGPoint::new(point(x), point(y)),
            CGSize::new(point(width), point(height)),
        )
    };
    (
        rect(left, top, right - left, bottom - top),
        rect(bounds.x - left, bounds.y - top, bounds.width, bounds.height),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> MacosLayerRect {
        MacosLayerRect {
            x,
            y,
            width,
            height,
        }
    }

    fn cg(x: f64, y: f64, width: f64, height: f64) -> CGRect {
        CGRect::new(CGPoint::new(x, y), CGSize::new(width, height))
    }

    #[test]
    fn a_clip_moves_the_visible_frame_and_leaves_the_content_in_place() {
        let placement = Placement {
            bounds: rect(20.0, 40.0, 200.0, 100.0),
            clip: Some(rect(0.0, 60.0, 120.0, 400.0)),
            corner_radius: 0.0,
            scale: 2.0,
        };
        let (visible, content) = layer_frames(placement);
        assert_eq!(visible, cg(10.0, 30.0, 50.0, 40.0));
        assert_eq!(content, cg(0.0, -10.0, 100.0, 50.0));
    }

    #[test]
    fn a_clip_outside_the_bounds_shows_nothing() {
        let (visible, _) = layer_frames(Placement {
            bounds: rect(0.0, 0.0, 100.0, 100.0),
            clip: Some(rect(300.0, 300.0, 50.0, 50.0)),
            corner_radius: 0.0,
            scale: 1.0,
        });
        assert_eq!((visible.size.width, visible.size.height), (0.0, 0.0));
    }

    #[test]
    fn invalid_rectangles_are_refused() {
        assert!(!rect(f32::NAN, 0.0, 1.0, 1.0).valid());
        assert!(!rect(0.0, 0.0, -1.0, 1.0).valid());
        assert!(rect(-5.0, 0.0, 1.0, 1.0).valid());
    }
}
