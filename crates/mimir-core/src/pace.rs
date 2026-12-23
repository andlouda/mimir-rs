//! How fast something may happen: so many at once, and after that one each
//! time a span has passed. The gate of the control interface holds its
//! clients to such paces (`docs/SPEC.md`, "Grenzen je Client").

/// The most that may happen: `at_once` in a row, then one every `every_ms`
/// milliseconds. What is not used grows back at the same rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    pub at_once: u64,
    pub every_ms: u64,
}

impl Limit {
    /// How far ahead of the clock [`Pace::until`] may be.
    fn most(self) -> u64 {
        self.at_once.saturating_mul(self.every_ms)
    }
}

/// How much of a [`Limit`] is used up, in one number: the moment at which
/// nothing would be used any more.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pace {
    until: u64,
}

impl Pace {
    /// Whether one more may happen at `now` (milliseconds).
    pub fn has_room(self, now: u64, limit: Limit) -> bool {
        self.owed(now, limit) + limit.every_ms <= limit.most()
    }

    /// Counts one that happens at `now`. Asks nothing: call it after
    /// [`Pace::has_room`].
    pub fn count(&mut self, now: u64, limit: Limit) {
        self.until = now
            .saturating_add(self.owed(now, limit))
            .saturating_add(limit.every_ms);
    }

    /// Whether nothing is used up any more: such a pace need not be kept.
    pub fn is_rested(self, now: u64, limit: Limit) -> bool {
        self.owed(now, limit) == 0
    }

    /// How far ahead of the clock it is. A clock that was set back leaves
    /// more than there can be; that counts as nothing, or the client would
    /// be held for as long as the clock was set back.
    fn owed(self, now: u64, limit: Limit) -> u64 {
        let owed = self.until.saturating_sub(now);
        if owed > limit.most() {
            0
        } else {
            owed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const THREE: Limit = Limit {
        at_once: 3,
        every_ms: 500,
    };

    /// Takes one if there is room, and says whether there was.
    fn take(pace: &mut Pace, now: u64) -> bool {
        let room = pace.has_room(now, THREE);
        if room {
            pace.count(now, THREE);
        }
        room
    }

    #[test]
    fn so_many_go_at_once_and_then_one_each_span() {
        let mut pace = Pace::default();
        let at_once: Vec<bool> = (0..5).map(|_| take(&mut pace, 1_000)).collect();
        assert_eq!(at_once, [true, true, true, false, false]);
        assert!(!take(&mut pace, 1_499));
        assert!(take(&mut pace, 1_500));
        assert!(!take(&mut pace, 1_500));
        // Rested, it takes all of them again and no more.
        assert!(pace.is_rested(60_000, THREE));
        let again: Vec<bool> = (0..4).map(|_| take(&mut pace, 60_000)).collect();
        assert_eq!(again, [true, true, true, false]);
    }

    #[test]
    fn a_clock_that_was_set_back_holds_nobody() {
        let mut pace = Pace::default();
        assert!(take(&mut pace, 1_000_000));
        assert!(take(&mut pace, 1_000));
        // And the limit still counts by the clock as it is now.
        assert!(take(&mut pace, 1_000));
        assert!(take(&mut pace, 1_000));
        assert!(!take(&mut pace, 1_000));
    }
}
