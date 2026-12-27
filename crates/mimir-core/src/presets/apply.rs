//! Carrying a preset out: first everything that gets stricter, then, after
//! the user's yes, everything that opens, or nothing of it.
//!
//! The order is the point. A click that takes something voids every yes given
//! before it (`crate::access`, `State::took_away`), so the question comes
//! after the taking. And what the preset restricts has to be written before
//! anything opens beside it: "Open development" with a developer mode that
//! could not be told to end would never end.

use super::plan::{Gives, Narrowing, Opening, Plan, Posture};
use super::Preset;

/// How long something that was taken away stays away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Taken {
    /// Written where it lasts.
    Kept,
    /// In force, and gone with this run: nothing could be written.
    ThisRunOnly,
    /// Not in force.
    Not,
}

/// The switches a preset moves: the register of restrictions and the gate in
/// the program, a small machine in the tests. No client reaches an
/// implementation of it.
pub trait Switches {
    /// What holds right now, read anew.
    fn posture(&self) -> Posture;
    /// Takes one thing away, as the user's click on its own switch would. It
    /// must never open anything, whatever holds by now.
    fn take(&mut self, what: Narrowing) -> Taken;
    /// Opens one thing. It has to find the grant of the user's confirmed
    /// ticket for exactly this; without one it is `false` and nothing opens.
    fn give(&mut self, what: Opening) -> bool;
}

/// What the user is asked: these openings, all of them or none. It cannot be
/// copied, and [`open`] uses it up: one yes, once.
#[derive(Debug, PartialEq, Eq)]
pub struct Question {
    preset: Preset,
    opens: Vec<Opening>,
}

impl Question {
    /// Every line the question has to show.
    pub fn opens(&self) -> &[Opening] {
        &self.opens
    }
}

/// What comes after the click on "Apply".
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    /// Nothing opens: the preset is in force, for as long as
    /// [`Narrowed::taken`] says.
    Nothing,
    Ask(Question),
    /// What would open is not what the user saw: the comparison is shown
    /// again, as it is now.
    ShowAgain(Plan),
    /// Nothing can be opened now.
    NotNow(Gives),
    /// Something of the stricter part is not in force or does not last, so
    /// nothing opens beside it.
    NotAllTaken,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Narrowed {
    /// Everything that was taken away, and how long it holds.
    pub taken: Vec<(Narrowing, Taken)>,
    pub next: Next,
}

/// The user clicked "Apply" under this plan. Everything stricter is carried
/// out, by what holds now and not by what the plan showed: the stricter
/// direction never waits.
pub fn narrow(preset: &Preset, shown: &Plan, switches: &mut impl Switches) -> Narrowed {
    let plan = preset.plan(&switches.posture());
    let mut taken = Vec::new();
    for what in plan.takes() {
        taken.push((*what, switches.take(*what)));
    }
    let all_kept = taken.iter().all(|(_, held)| *held == Taken::Kept);
    let after = preset.plan(&switches.posture());
    let next = if after.has_more_to_take() {
        Next::NotAllTaken
    } else if after.opens().is_empty() {
        Next::Nothing
    } else if !all_kept {
        Next::NotAllTaken
    } else if after.gives() != Gives::Possible {
        Next::NotNow(after.gives())
    } else if after.opens() != shown.opens() {
        Next::ShowAgain(after)
    } else {
        Next::Ask(Question {
            preset: *preset,
            opens: after.opens().to_vec(),
        })
    };
    Narrowed { taken, next }
}

/// What became of the yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opened {
    /// The preset is in force.
    All,
    /// Something changed since the question was put. Nothing was opened.
    Overtaken,
    /// This one could not be opened, and what had been was taken back.
    /// `left_open`: what could not be taken back, or only for this run, for
    /// the window to say.
    Failed {
        at: Opening,
        left_open: Vec<Opening>,
    },
}

/// The user said yes to this question, and the gate granted it: all of it
/// opens or none.
pub fn open(yes: Question, switches: &mut impl Switches) -> Opened {
    let now = yes.preset.plan(&switches.posture());
    if now.gives() != Gives::Possible || now.opens() != yes.opens || now.has_more_to_take() {
        return Opened::Overtaken;
    }
    for (place, what) in yes.opens.iter().enumerate() {
        if switches.give(*what) {
            continue;
        }
        // The one that failed as well: it may have got halfway.
        let mut left_open = Vec::new();
        for given in yes.opens[..=place].iter().rev() {
            if switches.take(given.undone_by()) != Taken::Kept {
                left_open.push(*given);
            }
        }
        return Opened::Failed {
            at: *what,
            left_open,
        };
    }
    Opened::All
}
