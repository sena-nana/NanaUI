//! Which primitives came to draw otherwise since a reader last asked.
//!
//! A [`DrawStamp`](super::stamps::DrawStamp) says of one primitive whether it
//! draws as it did; to find the few that do not a painter would ask for every
//! primitive in view. The scene knows them when it makes them: it writes a
//! primitive in one place ([`super::store`]) and gives a row of the projection
//! tables a new number in one place ([`super::rows`]). Both are written down
//! here as they happen, and a reader says how far it had read ([`DrawCursor`]).
//!
//! The lists are short. A reader that has fallen behind one, or that read
//! another scene, is told so and looks at everything it shows.

use super::*;

/// A list of what changed, numbered from the first thing it ever held.
#[derive(Debug)]
pub(super) struct DrawLog<T> {
    /// No two lists of the process share one: what a cursor of another says
    /// is not taken for a place in this one.
    id: u64,
    /// How many entries came before the first of `entries`.
    gone: u64,
    entries: Vec<T>,
}

/// How far into a [`DrawLog`] a reader is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    log: u64,
    read: u64,
}

impl<T> Default for DrawLog<T> {
    fn default() -> Self {
        Self {
            id: next_primitive_revision(),
            gone: 0,
            entries: Vec::new(),
        }
    }
}

impl<T> Clone for DrawLog<T> {
    /// The copy goes its own way from here: it is another list, and has said
    /// nothing yet.
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl<T> DrawLog<T> {
    /// More than this between two frames is no small change.
    pub(super) const HOLDS: usize = 1024;

    pub(super) fn push(&mut self, entry: T) {
        if self.entries.len() >= Self::HOLDS {
            self.gone += self.entries.len() as u64;
            self.entries.clear();
        }
        self.entries.push(entry);
    }

    /// Anything may have changed: no reader is told less.
    pub(super) fn everything(&mut self) {
        self.gone += self.entries.len() as u64 + 1;
        self.entries.clear();
    }

    fn end(&self) -> Place {
        Place {
            log: self.id,
            read: self.gone + self.entries.len() as u64,
        }
    }

    /// What came after `from`, or `None` if that is not known.
    fn since(&self, from: Place) -> Option<&[T]> {
        let at = from.read.checked_sub(self.gone)?;
        (from.log == self.id)
            .then(|| self.entries.get(at as usize..))
            .flatten()
    }
}

/// How far a reader of [`UiScene::draws_changed`] has read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawCursor {
    primitives: Place,
    rows: Place,
}

impl UiScene {
    /// Moves `cursor` up to now and puts into `changed` where each primitive
    /// is held whose [`DrawStamp`] became another since it was last moved,
    /// in no order, some of them twice and some that are not held any more.
    ///
    /// `false` if the scene cannot say, and any of them may have: the first
    /// time a reader asks, and after a change of much of the page. A
    /// primitive the scene has no stamp for is in neither answer: the reader
    /// looks at those every time.
    pub fn draws_changed(
        &self,
        cursor: &mut Option<DrawCursor>,
        changed: &mut Vec<PrimitiveHandle>,
    ) -> bool {
        changed.clear();
        // The rows are written down as they are filled.
        let _ = self.derived_projection();
        let written = &self.primitives.changed;
        let rows = self.changed_rows.lock().expect("changed rows");
        let now = DrawCursor {
            primitives: written.end(),
            rows: rows.end(),
        };
        let Some(from) = cursor.replace(now) else {
            return false;
        };
        let (Some(written), Some(rows)) = (written.since(from.primitives), rows.since(from.rows))
        else {
            return false;
        };
        changed.extend_from_slice(written);
        for &node in rows {
            changed.extend(self.primitives.handles_of(node));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_is_told_what_came_after_it_or_that_nobody_knows() {
        let mut log = DrawLog::default();
        log.push(1);
        let from = log.end();
        assert_eq!(log.since(from), Some(&[][..]));
        log.push(2);
        log.push(3);
        assert_eq!(log.since(from), Some(&[2, 3][..]));
        let late = log.end();
        // Another list, though it says the same.
        assert_eq!(log.clone().since(late), None);
        log.everything();
        assert_eq!(log.since(late), None);
        assert_eq!(log.since(log.end()), Some(&[][..]));
        let from = log.end();
        for entry in 0..=DrawLog::<i32>::HOLDS as i32 {
            log.push(entry);
        }
        assert_eq!(log.since(from), None, "the list let go of what came first");
    }
}
