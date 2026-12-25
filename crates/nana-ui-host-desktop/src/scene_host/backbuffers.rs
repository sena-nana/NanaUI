//! What a window's swapchain holds, for partial presentation.
//!
//! A flip-model swapchain hands back a buffer that still shows the frame it
//! was last painted with, some presents ago. The painter can repaint just
//! what changed since, if it is told what that frame was: the
//! [`SurfaceCursor`] it returned when it painted the buffer. This is only the
//! shelf those cursors sit on, one per buffer, with the one for the frame on
//! screen beside them. What has changed since a cursor is the painter's to
//! work out, from the same scene and host texture damage histories it
//! repaints its own retained pixels from.

use std::collections::HashMap;

use nana_ui_core::geometry::PhysicalRect;
use nana_ui_renderer::scene_paint::{SurfaceCursor, TargetPainted};

#[derive(Default)]
pub(super) struct WindowBackbuffers {
    /// The swapchain configuration the cursors below were recorded under. A
    /// reconfigured swapchain has new buffers, which hold nothing.
    configure_generation: u64,
    buffers: HashMap<u32, SurfaceCursor>,
    /// The frame on screen: the one presented last, when the painter painted
    /// it and can tell a later frame from it by damage.
    front: Option<SurfaceCursor>,
}

impl WindowBackbuffers {
    fn follow(&mut self, configure_generation: u64) {
        if self.configure_generation != configure_generation {
            self.configure_generation = configure_generation;
            self.buffers.clear();
            self.front = None;
        }
    }

    /// What `buffer` shows as it is handed back for a new frame: the cursor
    /// of the frame last presented from it, when the swapchain kept its
    /// pixels and says which buffer this is.
    pub(super) fn held(
        &mut self,
        configure_generation: u64,
        buffer: Option<u32>,
        preserved: bool,
    ) -> Option<SurfaceCursor> {
        self.follow(configure_generation);
        if !preserved {
            return None;
        }
        self.buffers.get(&buffer?).cloned()
    }

    /// Record the frame now being presented from `buffer`, and say which
    /// part of the window it changes on screen, for presenting it with a
    /// dirty rectangle; `None` to present it whole.
    ///
    /// The painter wrote `painted.damage` to bring its buffer up from the
    /// frame that buffer held, which is some presents old. What the
    /// compositor has to be told is how the new frame differs from the one
    /// on screen. The first covers the second only while the frame on screen
    /// is one the new frame is told from by damage too. That frame was
    /// recorded here after the buffer's was, and frames are painted in the
    /// order they are presented, so it is no older than the buffer's and
    /// what it lacks is part of what the buffer lacked. A frame on screen
    /// that broke off (other presentation parameters, pixels the GPU was
    /// moving, an output the painter did not paint) may differ from the new
    /// one anywhere.
    ///
    /// `painted` is empty for a frame the painter did not paint onto the
    /// buffer itself, and carries no cursor for one it cannot vouch for: the
    /// next frame there repaints it whole.
    pub(super) fn present(
        &mut self,
        configure_generation: u64,
        buffer: Option<u32>,
        painted: TargetPainted,
    ) -> Option<PhysicalRect> {
        self.follow(configure_generation);
        let on_screen = self.front.take();
        let screen_damage = painted
            .damage
            .filter(|rect| rect.width > 0 && rect.height > 0)
            .zip(on_screen.zip(painted.cursor.as_ref()))
            .and_then(|(written, (front, new))| front.leads_to(new).then_some(written));
        self.front = painted.cursor.clone();
        match (buffer, painted.cursor) {
            (Some(buffer), Some(cursor)) => {
                self.buffers.insert(buffer, cursor);
            }
            (Some(buffer), None) => {
                self.buffers.remove(&buffer);
            }
            // Some buffer was written and nothing says which: none of them
            // is known to hold what its cursor says any more.
            (None, _) => self.buffers.clear(),
        }
        screen_damage
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cursor(tag: u64) -> SurfaceCursor {
        nana_ui_renderer::__framework::surface_cursor_for_test(tag)
    }

    fn tag(cursor: Option<SurfaceCursor>) -> Option<u64> {
        cursor.map(|cursor| nana_ui_renderer::__framework::surface_cursor_test_tag(&cursor))
    }

    const WRITTEN: PhysicalRect = PhysicalRect {
        x: 4,
        y: 6,
        width: 20,
        height: 10,
    };

    /// A frame the painter wrote whole.
    fn whole(cursor: Option<SurfaceCursor>) -> TargetPainted {
        TargetPainted {
            damage: None,
            cursor,
        }
    }

    /// A frame the painter confined to `WRITTEN`.
    fn partial(cursor: Option<SurfaceCursor>) -> TargetPainted {
        TargetPainted {
            damage: Some(WRITTEN),
            cursor,
        }
    }

    #[test]
    fn each_buffer_of_a_flip_ring_comes_back_with_its_own_cursor() {
        let mut shelf = WindowBackbuffers::default();
        // Nothing is known of a buffer before its first present.
        for buffer in 0..3 {
            assert_eq!(tag(shelf.held(1, Some(buffer), true)), None);
            shelf.present(1, Some(buffer), whole(Some(cursor(10 + u64::from(buffer)))));
        }
        // Each comes back showing the frame it was presented with, however
        // many frames the others have shown since.
        assert_eq!(tag(shelf.held(1, Some(0), true)), Some(10));
        shelf.present(1, Some(0), whole(Some(cursor(13))));
        assert_eq!(tag(shelf.held(1, Some(1), true)), Some(11));
        assert_eq!(tag(shelf.held(1, Some(2), true)), Some(12));
        assert_eq!(tag(shelf.held(1, Some(0), true)), Some(13));
    }

    #[test]
    fn a_buffer_that_did_not_keep_its_pixels_holds_nothing_this_frame() {
        let mut shelf = WindowBackbuffers::default();
        shelf.present(1, Some(0), whole(Some(cursor(1))));
        assert_eq!(tag(shelf.held(1, Some(0), false)), None);
        // What is presented from it is still recorded for the next time.
        shelf.present(1, Some(0), whole(Some(cursor(2))));
        assert_eq!(tag(shelf.held(1, Some(0), true)), Some(2));
    }

    #[test]
    fn a_frame_from_a_buffer_nobody_names_leaves_every_buffer_unknown() {
        let mut shelf = WindowBackbuffers::default();
        shelf.present(1, Some(0), whole(Some(cursor(1))));
        shelf.present(1, Some(1), whole(Some(cursor(2))));
        // One of the buffers was written, and nothing says which.
        shelf.present(1, None, whole(Some(cursor(3))));
        assert_eq!(tag(shelf.held(1, None, true)), None);
        assert_eq!(tag(shelf.held(1, Some(0), true)), None);
        assert_eq!(tag(shelf.held(1, Some(1), true)), None);
    }

    #[test]
    fn a_frame_the_painter_cannot_vouch_for_forgets_only_its_own_buffer() {
        let mut shelf = WindowBackbuffers::default();
        shelf.present(1, Some(0), whole(Some(cursor(1))));
        shelf.present(1, Some(1), whole(Some(cursor(2))));
        shelf.present(1, Some(0), whole(None));
        assert_eq!(tag(shelf.held(1, Some(0), true)), None);
        assert_eq!(tag(shelf.held(1, Some(1), true)), Some(2));
    }

    #[test]
    fn a_reconfigured_swapchain_holds_nothing() {
        let mut shelf = WindowBackbuffers::default();
        shelf.present(1, Some(0), whole(Some(cursor(1))));
        shelf.present(1, Some(1), whole(Some(cursor(2))));
        assert_eq!(tag(shelf.held(2, Some(0), true)), None);
        assert_eq!(tag(shelf.held(2, Some(1), true)), None);
        // And a present under the new configuration drops what the old one
        // recorded, even for a buffer it does not name, and has nothing on
        // screen to go by.
        let mut shelf = WindowBackbuffers::default();
        shelf.present(1, Some(1), whole(Some(cursor(2))));
        assert_eq!(shelf.present(2, Some(0), partial(Some(cursor(3)))), None);
        assert_eq!(tag(shelf.held(2, Some(1), true)), None);
        assert_eq!(tag(shelf.held(2, Some(0), true)), Some(3));
    }

    #[test]
    fn what_a_buffer_took_is_what_the_screen_takes_while_the_screen_is_on_its_line() {
        let mut shelf = WindowBackbuffers::default();
        // Nothing is on screen yet.
        assert_eq!(shelf.present(1, Some(0), partial(Some(cursor(1)))), None);
        assert_eq!(shelf.present(1, Some(1), whole(Some(cursor(2)))), None);
        // Buffer 0 comes back two frames behind; the screen shows frame 2,
        // which the new frame is told from by damage.
        assert_eq!(
            shelf.present(1, Some(0), partial(Some(cursor(3)))),
            Some(WRITTEN)
        );
        // The frame just recorded is the one on screen for the next, and
        // never for itself: a frame that leaves no cursor is presented
        // whole, and so is the one after it.
        assert_eq!(shelf.present(1, Some(1), partial(None)), None);
        assert_eq!(shelf.present(1, Some(0), partial(Some(cursor(5)))), None);
        assert_eq!(
            shelf.present(1, Some(1), partial(Some(cursor(6)))),
            Some(WRITTEN)
        );
        // A frame the painter wrote whole changes the whole screen.
        assert_eq!(shelf.present(1, Some(0), whole(Some(cursor(7)))), None);
    }

    #[test]
    fn a_frame_on_screen_that_broke_off_is_presented_past_whole() {
        let on_line = cursor;
        let off_line = |tag| nana_ui_renderer::__framework::surface_cursor_for_test_on(9, tag);
        let mut shelf = WindowBackbuffers::default();
        shelf.present(1, Some(0), whole(Some(on_line(1))));
        // Buffer 1 shows a frame of another line: other presentation
        // parameters, say, for one frame.
        shelf.present(1, Some(1), whole(Some(off_line(2))));
        // Buffer 0 still holds frame 1 and is brought up from it, but the
        // screen shows the frame that broke off, which may differ from the
        // new one anywhere.
        assert_eq!(tag(shelf.held(1, Some(0), true)), Some(1));
        assert_eq!(shelf.present(1, Some(0), partial(Some(on_line(3)))), None);
        // The frame after that is told from the one on screen again. Buffer
        // 1's cursor is of the other line, so the painter writes it whole:
        // its concern, not this shelf's.
        assert_eq!(tag(shelf.held(1, Some(1), true)), Some(2));
        assert_eq!(
            shelf.present(1, Some(1), partial(Some(on_line(4)))),
            Some(WRITTEN)
        );
    }
}
