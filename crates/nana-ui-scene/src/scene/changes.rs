//! What changed in a scene, as whoever keeps something made from it reads
//! it: the bits of [`super::change`], gathered as the scene is written and
//! kept by position.
//!
//! A painter keeps a batch it recorded and pixels it painted; a host keeps
//! geometry it mirrored into a platform compositor. Each is good until
//! something it was made from changes, and the scene says what did as a set
//! of reasons ([`SceneChanges`]) rather than as counters to compare.
//!
//! The scene does not hand the reasons out and forget them. It numbers each
//! time it records any (a *revision*), and keeps, for every reason, the
//! revision it last happened at. A reader keeps the [`SceneChangeMark`] of
//! what it made its artifact from and asks a later mark what happened since
//! ([`SceneChangeMark::changes_since`]): every reason whose last revision is
//! after the reader's. So
//!
//! - a reader that skipped frames gets the union of all it skipped: the
//!   answer is read by position, and no revision between is dropped, since
//!   what is kept is a last occurrence per reason and not a window of
//!   revisions that could overflow;
//! - any number of readers ask, each from its own mark, and none takes
//!   anything from another: asking writes nothing;
//! - a reader with nothing to measure from (a target built again, the first
//!   frame on a device) has no mark, and is told [`SceneChanges::EVERYTHING`];
//!   so is one whose mark is of another scene, a clone included.
//!
//! A reader that can only keep a key to compare or hash keeps a
//! [`SceneChangeStamp`]: where the reasons of one row last happened.

use super::change::{ChangeSet, reads};
use super::*;

/// Reasons a scene changed: a set of the bits the scene itself decides what
/// a delta costs by.
///
/// A reader does not test single bits but a *row*: the reasons that void
/// what it keeps. Three rows are named here, one for each judgement the
/// painter and the hosts make. The reasons themselves have no public names:
/// [`std::fmt::Debug`] prints the rows a set has a reason of.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SceneChanges(ChangeSet);

impl SceneChanges {
    /// Nothing happened.
    pub const NONE: Self = Self(ChangeSet::EMPTY);
    /// Every reason: what a reader with nothing to measure from is told.
    pub const EVERYTHING: Self = Self(ChangeSet::ALL);
    /// What the scene draws changed. A batch recorded from it, pixels
    /// painted from it and anything listed from its primitives are what they
    /// were exactly while this is absent. It comes with every new
    /// [`UiScene::instance_id`], and only with one.
    pub const DRAWN: Self = Self(reads::DRAWN);
    /// Presentation restarted in a way no damage describes: a compositor
    /// layer's sample, a group gaining or losing members, a per-glyph or
    /// payload presentation reaching its end or its clock running
    /// backwards, the surface generation. Pixels kept from before are not a
    /// base to repaint the scene's damage onto.
    pub const PRESENTATION_RESTARTED: Self = Self(reads::PRESENTATION_RESTARTED);
    /// An answer derived from where the scene's nodes stand, how they are
    /// transformed and what clips them is to be derived again: the scene
    /// was written ([`Self::DRAWN`]), or what is presented moved what nodes
    /// inherit. An idle flush is neither, which is what lets a host
    /// mirroring this geometry skip the scan.
    pub const PROJECTION: Self = Self(reads::PROJECTION);

    pub const fn union(self, other: Self) -> Self {
        Self(self.0.or(other.0))
    }

    /// Whether any reason of `row` is in the set.
    pub const fn intersects(self, row: Self) -> bool {
        self.0.intersects(row.0)
    }

    pub const fn is_empty(self) -> bool {
        self.0.is_empty()
    }

    /// The set as the scene's own table has it.
    #[cfg(test)]
    pub(super) const fn set(self) -> ChangeSet {
        self.0
    }
}

impl std::ops::BitOr for SceneChanges {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        self.union(other)
    }
}

impl std::fmt::Debug for SceneChanges {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if *self == Self::EVERYTHING {
            return f.write_str("EVERYTHING");
        }
        let mut rows = f.debug_set();
        for (row, name) in [
            (Self::DRAWN, "DRAWN"),
            (Self::PRESENTATION_RESTARTED, "PRESENTATION_RESTARTED"),
            (Self::PROJECTION, "PROJECTION"),
        ] {
            if self.intersects(row) {
                rows.entry(&format_args!("{name}"));
            }
        }
        rows.finish()
    }
}

/// What the scene keeps of its changes: how many times it recorded any, and
/// when each reason last happened.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ChangeLog {
    revision: u64,
    last: [u64; ChangeSet::WIDTH],
}

impl ChangeLog {
    fn record(&mut self, reasons: ChangeSet) {
        let mut bits = reasons.bits();
        if bits == 0 {
            return;
        }
        self.revision += 1;
        while bits != 0 {
            self.last[bits.trailing_zeros() as usize] = self.revision;
            bits &= bits - 1;
        }
    }

    /// The revision any reason of `row` last happened at; zero if none has.
    const fn last_of(&self, row: ChangeSet) -> u64 {
        let mut bits = row.bits();
        let mut last = 0;
        while bits != 0 {
            let at = self.last[bits.trailing_zeros() as usize];
            if at > last {
                last = at;
            }
            bits &= bits - 1;
        }
        last
    }

    fn since(&self, revision: u64) -> ChangeSet {
        let mut bits = 0;
        for (bit, last) in self.last.iter().enumerate() {
            if *last > revision {
                bits |= 1 << bit;
            }
        }
        ChangeSet::from_bits(bits)
    }
}

/// The counters a reader compared before the reasons crossed the boundary,
/// kept beside them in debug builds so that every answer given from the
/// reasons is held against the one the counters gave.
#[cfg(debug_assertions)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Counters {
    instance: u64,
    attribute: u64,
    presentation: u64,
}

#[cfg(debug_assertions)]
impl Counters {
    /// Whether the counters say a reader of `row` keeps what it has between
    /// `self` and `other`; `None` for a row no counter stood for.
    fn same(&self, other: &Self, row: ChangeSet) -> Option<bool> {
        let drawn = self.instance == other.instance;
        let presented = self.presentation == other.presentation;
        let projected = drawn && self.attribute == other.attribute;
        if row == reads::DRAWN {
            Some(drawn)
        } else if row == reads::PRESENTATION_RESTARTED {
            Some(presented)
        } else if row == reads::PROJECTION {
            Some(projected)
        } else if row == reads::DRAWN.or(reads::PRESENTATION_RESTARTED) {
            Some(drawn && presented)
        } else if row
            == reads::DRAWN
                .or(reads::PRESENTATION_RESTARTED)
                .or(reads::PROJECTION)
        {
            Some(projected && presented)
        } else {
            None
        }
    }
}

/// Where a scene's record of its changes stands at one moment.
///
/// Kept by a reader beside what it made from the scene, and asked later
/// what happened since ([`Self::changes_since`]). It holds no node and is
/// `Copy`; taking one writes nothing to the scene.
#[derive(Clone, Copy)]
pub struct SceneChangeMark {
    stream: u64,
    log: ChangeLog,
    #[cfg(debug_assertions)]
    counters: Counters,
}

impl SceneChangeMark {
    /// Every reason the scene recorded between `earlier` and this mark.
    ///
    /// [`SceneChanges::EVERYTHING`] if the two are of different scenes: a
    /// clone is another scene. Which of the two marks is the later one does
    /// not matter, so the answer is the same whichever a reader holds.
    pub fn changes_since(&self, earlier: &Self) -> SceneChanges {
        if self.stream != earlier.stream {
            return SceneChanges::EVERYTHING;
        }
        let (later, earlier) = if self.log.revision >= earlier.log.revision {
            (self, earlier)
        } else {
            (earlier, self)
        };
        let since = later.log.since(earlier.log.revision);
        #[cfg(debug_assertions)]
        for row in [
            reads::DRAWN,
            reads::PRESENTATION_RESTARTED,
            reads::PROJECTION,
        ] {
            debug_assert_eq!(
                Some(!since.intersects(row)),
                later.counters.same(&earlier.counters, row),
                "the reasons since a mark ({since:?}) and the counters a reader \
                 compared before them disagree about {row:?}"
            );
        }
        SceneChanges(since)
    }

    /// Where the reasons of `row` last happened: equal between two marks
    /// exactly if none of them happened in between.
    pub fn stamp(&self, row: SceneChanges) -> SceneChangeStamp {
        SceneChangeStamp {
            stream: self.stream,
            row: row.0,
            revision: self.log.last_of(row.0),
            #[cfg(debug_assertions)]
            shadow: self.counters,
        }
    }
}

impl std::fmt::Debug for SceneChangeMark {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SceneChangeMark")
            .field("stream", &self.stream)
            .field("revision", &self.log.revision)
            .finish()
    }
}

/// Where the reasons of one row last happened in one scene: a key for a
/// reader that compares or hashes what it kept, rather than asking what
/// happened ([`SceneChangeMark::stamp`], [`UiScene::change_stamp`]).
///
/// Two stamps of the same row are equal exactly if they are of the same
/// scene and no reason of the row happened between them. Stamps of
/// different rows are never equal, in any build: where one row last
/// happened says nothing of another, though the two numbers may agree.
#[derive(Clone, Copy)]
pub struct SceneChangeStamp {
    stream: u64,
    row: ChangeSet,
    revision: u64,
    #[cfg(debug_assertions)]
    shadow: Counters,
}

impl PartialEq for SceneChangeStamp {
    fn eq(&self, other: &Self) -> bool {
        if self.row != other.row {
            return false;
        }
        let same = self.stream == other.stream && self.revision == other.revision;
        #[cfg(debug_assertions)]
        if self.stream == other.stream
            && let Some(counted) = self.shadow.same(&other.shadow, self.row)
        {
            debug_assert_eq!(
                same, counted,
                "a stamp of {:?} and the counters a reader compared before it disagree",
                self.row
            );
        }
        same
    }
}

impl Eq for SceneChangeStamp {}

impl std::hash::Hash for SceneChangeStamp {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.stream.hash(state);
        self.row.bits().hash(state);
        self.revision.hash(state);
    }
}

impl std::fmt::Debug for SceneChangeStamp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SceneChangeStamp")
            .field("stream", &self.stream)
            .field("row", &SceneChanges(self.row))
            .field("revision", &self.revision)
            .finish()
    }
}

impl UiScene {
    /// Where the scene's record of its changes stands now.
    pub fn change_mark(&self) -> SceneChangeMark {
        SceneChangeMark {
            stream: self.stream_id,
            log: self.changes,
            #[cfg(debug_assertions)]
            counters: self.counters(),
        }
    }

    /// Where the reasons of `row` last happened: [`SceneChangeMark::stamp`]
    /// of the mark the scene stands at, without taking the mark.
    pub fn change_stamp(&self, row: SceneChanges) -> SceneChangeStamp {
        SceneChangeStamp {
            stream: self.stream_id,
            row: row.0,
            revision: self.changes.last_of(row.0),
            #[cfg(debug_assertions)]
            shadow: self.counters(),
        }
    }

    #[cfg(debug_assertions)]
    fn counters(&self) -> Counters {
        Counters {
            instance: self.instance,
            attribute: self.epochs.attribute,
            presentation: self.epochs.presentation,
        }
    }

    /// The scene changed for `reasons`. Called where a change is published
    /// ([`Self::drawn_content_changed`], [`Self::presentation_changed`]) and
    /// nowhere else, so nothing is recorded that neither publishes.
    pub(super) fn record_changes(&mut self, reasons: ChangeSet) {
        self.changes.record(reasons);
    }

    /// The revision the reasons of `row` last happened at, for the
    /// accessors kept from before the reasons crossed the boundary.
    pub(super) const fn last_change_of(&self, row: ChangeSet) -> u64 {
        self.changes.last_of(row)
    }
}
