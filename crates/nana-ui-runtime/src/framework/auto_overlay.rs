//! The idle hide of media transport bars that let the runtime drive it
//! ([`crate::MediaTransportBar::auto_hide`]): routed input reveals or
//! conceals them, and the animation clock hides them when idle.

use std::sync::OnceLock;
use std::time::Instant;

use crate::StableNodeId;

/// What a routed event means to an auto-hidden bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OverlayActivity {
    /// Nothing the policy reacts to at once.
    None,
    /// The pointer moved, pressed or released here, over `target` when the
    /// event landed on a node.
    Pointer {
        x: f32,
        y: f32,
        target: Option<StableNodeId>,
    },
    Key,
    /// The pointer left the window.
    Leave,
}

/// The policy keeps `Instant`s; the runtime clock is a `Duration` from the
/// host's epoch. Any fixed origin keeps their differences, which is all the
/// policy compares.
pub fn origin() -> Instant {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    *ORIGIN.get_or_init(Instant::now)
}
