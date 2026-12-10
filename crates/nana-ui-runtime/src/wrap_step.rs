//! Stepping a keyboard highlight through a list that wraps at its ends.
//!
//! Every open choice list moves the same way: a drop-down's options, a
//! menu's rows, a menu bar's entries and the focus stops of an action menu.
//! Rows that cannot be landed on (disabled, a separator, filtered out by a
//! query) are skipped, and a step past either end comes back at the other.

/// Where a highlight goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WrapStep {
    /// The first row that can be landed on (Home).
    First,
    /// The last one (End).
    Last,
    /// This many such rows on, or back when negative, wrapping.
    By(i32),
}

impl WrapStep {
    /// The step Arrow Up / Down, Home and End ask for.
    pub(crate) fn from_vertical_key(key: &str) -> Option<Self> {
        match key {
            "ArrowDown" => Some(Self::By(1)),
            "ArrowUp" => Some(Self::By(-1)),
            "Home" => Some(Self::First),
            "End" => Some(Self::Last),
            _ => None,
        }
    }
}

/// The row `step` lands on among the `len` rows `selectable` admits.
///
/// `from` is where the highlight is. With none, or one on a row that cannot
/// be landed on, a forward step takes the first such row and a backward one
/// the last. `None` when no row can be landed on.
pub(crate) fn wrap_step(
    len: usize,
    from: Option<usize>,
    step: WrapStep,
    selectable: impl Fn(usize) -> bool,
) -> Option<usize> {
    let rows = || (0..len).filter(|&index| selectable(index));
    let count = rows().count();
    if count == 0 {
        return None;
    }
    let rank = from
        .filter(|&index| index < len && selectable(index))
        .map(|from| rows().take_while(|&index| index < from).count());
    let target = match (step, rank) {
        (WrapStep::First, _) => 0,
        (WrapStep::Last, _) => count - 1,
        (WrapStep::By(delta), Some(rank)) => {
            (rank as i64 + i64::from(delta)).rem_euclid(count as i64) as usize
        }
        (WrapStep::By(delta), None) if delta >= 0 => 0,
        (WrapStep::By(_), None) => count - 1,
    };
    rows().nth(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_skip_rows_that_cannot_be_landed_on_and_wrap() {
        // Rows 1 and 3 are disabled.
        let open = |index: usize| index != 1 && index != 3;
        let step = |from, step| wrap_step(5, from, step, open);
        assert_eq!(step(Some(0), WrapStep::By(1)), Some(2));
        assert_eq!(step(Some(4), WrapStep::By(1)), Some(0));
        assert_eq!(step(Some(0), WrapStep::By(-1)), Some(4));
        assert_eq!(step(Some(0), WrapStep::By(2)), Some(4));
        assert_eq!(step(Some(2), WrapStep::First), Some(0));
        assert_eq!(step(Some(2), WrapStep::Last), Some(4));
    }

    #[test]
    fn a_step_from_nowhere_takes_an_end() {
        let open = |index: usize| index != 0;
        assert_eq!(wrap_step(3, None, WrapStep::By(1), open), Some(1));
        assert_eq!(wrap_step(3, None, WrapStep::By(-1), open), Some(2));
        // A highlight on a row that cannot be landed on counts as none.
        assert_eq!(wrap_step(3, Some(0), WrapStep::By(1), open), Some(1));
        assert_eq!(wrap_step(3, Some(9), WrapStep::By(-1), open), Some(2));
        assert_eq!(wrap_step(3, None, WrapStep::By(1), |_| false), None);
        assert_eq!(wrap_step(0, None, WrapStep::First, |_| true), None);
    }
}
