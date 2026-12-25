//! What each pass over a scene did to the four artifacts it derives from its
//! records, tallied for tests: the projection tables, the frame plan, the
//! culling index and the extended-colour answer.
//!
//! Compiled for the crate's own tests only. Two passes take the artifacts
//! and store them back, and each is tallied on its own: a delta
//! ([`UiScene::apply_delta_with_moves`]) and a presentation
//! ([`UiScene::apply_presentation`], from where it takes them: a
//! presentation that returns before that, with nothing to present, is not
//! tallied). Either is tallied where it has stored them back, before the
//! audits read the scene.
//!
//! The five ways a culling index is written tally themselves, under the pass
//! they ran in, or as lazy when a read of the scene outside both built the
//! index. What an audit builds to compare against is not tallied.
//!
//! Projection tables left a pass as they entered it are tallied apart when
//! the pass recorded a reason of their row: those are tables kept past what
//! voids them, and a pass that tallies one is wrong.

use std::cell::Cell;
use std::sync::Arc;

use super::derived::SceneDerived;
use super::{FramePlan, UiScene};

/// What passes did to an artifact that is either there or not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fate {
    /// The pass began without it.
    pub absent: u64,
    /// It left the pass the one that entered it.
    pub kept: u64,
    /// The pass began with it and ended without it, or with another.
    pub dropped: u64,
}

/// What passes did to the projection tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProjectionFate {
    /// The pass began with no tables.
    pub absent: u64,
    /// Tables entered and the same ones left, and the pass said no reason
    /// their row reads.
    pub kept: u64,
    /// Tables entered and the pass set them aside.
    pub dropped: u64,
    /// Tables entered and the same ones left, though the pass said a
    /// reason their row reads, or that what is presented moved what nodes
    /// inherit: kept where they were to be set aside. Never, if the row
    /// decides.
    pub kept_past_row: u64,
    /// Tables were built inside the pass, whatever it began with.
    pub built_inside: u64,
}

/// What passes did to the culling index, which a pass can also patch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CullingFate {
    pub absent: u64,
    /// It left the pass untouched.
    pub kept: u64,
    /// It left the pass written by at least one of [`CullingWrites`] other
    /// than a build.
    pub patched: u64,
    /// The pass set it aside and built another.
    pub rebuilt: u64,
    pub dropped: u64,
}

/// Calls of each way a culling index is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CullingWrites {
    /// `VisibilityIndex::new`.
    pub built: u64,
    /// `refresh_bounds`: every bound derived again from the plan it holds.
    pub refresh_bounds: u64,
    /// `translate_subtree`.
    pub translate_subtree: u64,
    /// `refresh_subtree`.
    pub refresh_subtree: u64,
    /// `update` of at least one node.
    pub update: u64,
}

/// What the passes of one kind did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PassCounts {
    /// How many ran.
    pub runs: u64,
    pub projection: ProjectionFate,
    pub frame_plan: Fate,
    pub culling: CullingFate,
    pub extended_color: Fate,
    /// The writes of a culling index made inside them.
    pub culling_writes: CullingWrites,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DerivedCounts {
    pub delta: PassCounts,
    pub presentation: PassCounts,
    /// The writes of a culling index made outside both: a read of the scene
    /// that found none and built one.
    pub lazy_writes: CullingWrites,
    /// Projection tables built outside both, by a read of the scene.
    pub lazy_projection: LazyProjection,
}

/// Why a read of the scene built projection tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LazyProjection {
    /// The scene held none: a pass had set them aside, or none were built.
    pub from_nothing: u64,
}

/// Where a write of the culling index is tallied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pass {
    Delta,
    Presentation,
}

#[derive(Clone, Copy)]
enum Running {
    Lazy,
    In(Pass),
    Audit,
}

const NO_WRITES: CullingWrites = CullingWrites {
    built: 0,
    refresh_bounds: 0,
    translate_subtree: 0,
    refresh_subtree: 0,
    update: 0,
};
const NO_FATE: Fate = Fate {
    absent: 0,
    kept: 0,
    dropped: 0,
};
const NO_PASS: PassCounts = PassCounts {
    runs: 0,
    projection: ProjectionFate {
        absent: 0,
        kept: 0,
        dropped: 0,
        kept_past_row: 0,
        built_inside: 0,
    },
    frame_plan: NO_FATE,
    culling: CullingFate {
        absent: 0,
        kept: 0,
        patched: 0,
        rebuilt: 0,
        dropped: 0,
    },
    extended_color: NO_FATE,
    culling_writes: NO_WRITES,
};

thread_local! {
    static COUNTS: Cell<DerivedCounts> = const {
        Cell::new(DerivedCounts {
            delta: NO_PASS,
            presentation: NO_PASS,
            lazy_writes: NO_WRITES,
            lazy_projection: LazyProjection { from_nothing: 0 },
        })
    };
    static RUNNING: Cell<Running> = const { Cell::new(Running::Lazy) };
}

fn tally(change: impl FnOnce(&mut DerivedCounts)) {
    COUNTS.with(|counts| {
        let mut held = counts.get();
        change(&mut held);
        counts.set(held);
    });
}

impl DerivedCounts {
    fn pass(&mut self, pass: Pass) -> &mut PassCounts {
        match pass {
            Pass::Delta => &mut self.delta,
            Pass::Presentation => &mut self.presentation,
        }
    }
}

/// What this thread's passes tallied since the last call.
pub fn take() -> DerivedCounts {
    COUNTS.with(Cell::take)
}

/// One write of a culling index, tallied under what is running.
pub(super) fn culling_write(write: impl FnOnce(&mut CullingWrites)) {
    match RUNNING.with(Cell::get) {
        Running::Lazy => tally(|counts| write(&mut counts.lazy_writes)),
        Running::In(pass) => tally(|counts| write(&mut counts.pass(pass).culling_writes)),
        Running::Audit => {}
    }
}

/// Projection tables were built where the scene held none. Tallied when a
/// read built them; inside a pass they are the pass's
/// [`ProjectionFate::built_inside`].
pub(super) fn projection_built() {
    // Count actual builds, including temporary tables overwritten when the
    // pass restores its carried projection. Arc identity only tells us fate.
    match RUNNING.with(Cell::get) {
        Running::Lazy => tally(|counts| counts.lazy_projection.from_nothing += 1),
        Running::In(pass) => tally(|counts| counts.pass(pass).projection.built_inside += 1),
        Running::Audit => {}
    }
}

/// Whether an audit is running: what it does to the scene it builds is its
/// own.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn in_audit() -> bool {
    matches!(RUNNING.with(Cell::get), Running::Audit)
}

/// While it lives, writes of a culling index are an audit's and not tallied.
pub(super) struct Quiet(Running);

pub(super) fn quiet() -> Quiet {
    Quiet(RUNNING.with(|running| running.replace(Running::Audit)))
}

impl Drop for Quiet {
    fn drop(&mut self) {
        RUNNING.with(|running| running.set(self.0));
    }
}

/// What a pass began with. Writes of a culling index are the pass's from
/// here until it is dropped. A pass an audit runs, on the scene it builds to
/// compare against, is the audit's and not tallied.
pub(super) struct Entered {
    pass: Pass,
    before: Running,
    /// Weak, so that the pass finds the tables its own to write.
    projection: Option<std::sync::Weak<super::derived::SceneProjectionTables>>,
    /// How many times the scene had recorded a change as the pass began.
    revision: u64,
    frame_plan: Option<Arc<FramePlan>>,
    culling: bool,
    extended_color: bool,
    writes: CullingWrites,
}

impl Drop for Entered {
    fn drop(&mut self) {
        RUNNING.with(|running| running.set(self.before));
    }
}

impl Entered {
    pub(super) fn of(pass: Pass, carried: &SceneDerived, revision: u64) -> Self {
        let before = RUNNING.with(Cell::get);
        if !matches!(before, Running::Audit) {
            RUNNING.with(|running| running.set(Running::In(pass)));
        }
        Self {
            pass,
            before,
            projection: carried.projection.as_ref().map(Arc::downgrade),
            revision,
            frame_plan: carried.frame_plan.clone(),
            culling: carried.visibility.is_some(),
            extended_color: carried.extended_color.is_some(),
            writes: COUNTS.with(Cell::get).pass(pass).culling_writes,
        }
    }

    /// Tallies the pass against what `scene` holds as it leaves it.
    pub(super) fn left(self, scene: &UiScene) {
        if matches!(self.before, Running::Audit) {
            return;
        }
        let stood = !scene.changes_recorded_since(self.revision).intersects(
            super::change::reads::PROJECTION_TABLES
                .or(super::change::ChangeSet::PRESENTED_PROJECTION),
        );
        let guard = scene.derived.lock().expect("scene derived");
        let left = guard.as_deref();
        let projection = left.and_then(|derived| derived.projection.as_ref());
        let frame_plan = left.and_then(|derived| derived.frame_plan.as_ref());
        let culling = left.is_some_and(|derived| derived.visibility.is_some());
        let extended_color = left.is_some_and(|derived| derived.extended_color.is_some());
        tally(|counts| {
            let counts = counts.pass(self.pass);
            counts.runs += 1;
            let same = |entered: &std::sync::Weak<_>| {
                projection.is_some_and(|left| std::ptr::eq(Arc::as_ptr(left), entered.as_ptr()))
            };
            match &self.projection {
                None => counts.projection.absent += 1,
                Some(entered) if !same(entered) => counts.projection.dropped += 1,
                Some(_) if stood => counts.projection.kept += 1,
                Some(_) => counts.projection.kept_past_row += 1,
            }
            match &self.frame_plan {
                None => counts.frame_plan.absent += 1,
                Some(entered) if frame_plan.is_some_and(|left| Arc::ptr_eq(left, entered)) => {
                    counts.frame_plan.kept += 1;
                }
                Some(_) => counts.frame_plan.dropped += 1,
            }
            let writes = counts.culling_writes;
            match (self.culling, culling) {
                (false, _) => counts.culling.absent += 1,
                (true, false) => counts.culling.dropped += 1,
                (true, true) if writes.built != self.writes.built => counts.culling.rebuilt += 1,
                (true, true) if writes == self.writes => counts.culling.kept += 1,
                (true, true) => counts.culling.patched += 1,
            }
            match (self.extended_color, extended_color) {
                (false, _) => counts.extended_color.absent += 1,
                (true, true) => counts.extended_color.kept += 1,
                (true, false) => counts.extended_color.dropped += 1,
            }
        });
    }
}
