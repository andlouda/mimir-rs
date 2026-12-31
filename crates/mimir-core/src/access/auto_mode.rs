//! Auto mode of a pane (`docs/SPEC.md`, "Automodus eines Panes"): the user
//! lets the commands of AI clients run in one pane without a question,
//! all but the hard list of the judge
//! (`mimir_judge::command::auto_limits`).
//!
//! It goes the way of the switch for simple commands, and holds less long:
//!
//! - Only the window switches it on, as the user, with a ticket the user
//!   confirmed ([`Widening::AutoMode`]) and after its entry in the log
//!   ([`AUTO_ON`]). There is no tool for it and there must never be one.
//!   Anybody may switch it off ([`Gate::end_auto_for_client`]).
//! - It covers `run_command` and nothing else. Enter, a key and a text with
//!   keys in it ask as in every pane: what they set off is known to the
//!   shell, and the row on the screen is not that (finding H2 of the second
//!   review). Two exceptions while the user's one switch is on ([`open`]):
//!   text and Enter go to an agent that is in front in the pane
//!   ([`talking`]), and one line with its Enter at the prompt of a shell is
//!   a `run_command` with that line ([`shell_line`]).
//! - It lives in memory, for this run: no entry, no seal, nothing a restart
//!   or another window finds.
//! - It ends where the state is changed, before anything is written
//!   ([`State::end_auto`]): at the click of the user, where the pane is
//!   isolated (also in another window, `super::elsewhere`) or closed, and
//!   where a look finds the vault locked or, for a pane on an SSH host, the
//!   switch SSH gone. It never rests and comes back. Every end takes the
//!   panes along that took it over from this one, and each gets its entry
//!   with the reason ([`AUTO_OFF`], [`AutoEnd`]).
//! - It raises no level, counts only while the standing approvals count,
//!   and lifts nothing for an isolated pane: all of that is asked before
//!   it is.
//! - What it let through is judged once more right before it is carried out
//!   ([`Gate::auto_still_lets`]).
//!
//! Where a command stands is asked of the system of the pane's host, and
//! "below" counts only while the shell is in the directory it was in at the
//! first look or below it ([`ground`]). A command of the hard list is put to
//! the user without holding its client up ([`asked`]). Which panes clients
//! open take auto mode over is in [`births`].
//!
//! [`Widening::AutoMode`]: super::Widening::AutoMode

use std::collections::BTreeSet;
use std::sync::Arc;

use mimir_proto::control::{Level, RefusalCode, Tool};

use super::at_click::Seen;
use super::{fixed, open_call, Gate, PaneSession, PaneSite, Refusal, State, UserChange};
use crate::audit::AuditEntry;
use crate::talk_permit::TalkPermit;

mod asked;
mod births;
mod debt;
mod given;
mod ground;
mod open;
mod shell_line;
mod talk_mark;
mod talking;

pub(super) use asked::Answered;
use asked::Question;
pub use asked::{
    ANSWERED_BEFORE, ANSWER_LASTS, MOST_ASKED, MOST_ASKED_OF_A_CLIENT, QUESTION_ALLOWED,
    QUESTION_REFUSED,
};
pub(super) use births::Born;
pub use debt::OWED_KIND;
use given::Given;
pub(crate) use ground::hooks_may_leave_out;
pub use ground::use_gate_for_hooks;
use ground::Start;
pub use open::{BY_OPEN, OPEN_OFF, OPEN_ON};
pub use talk_mark::{read_talk_mark, TalkMark, PANE_TALKING};
pub use talking::is_talk;
use talking::Typing;
pub(super) use talking::{text_and_enter, TALKING_GONE};

/// What the audit entry says of a command that ran without a question
/// because its pane is in auto mode.
pub const PANE_AUTO: &str = "pane_auto";
/// The words of the entries for auto mode switched on and off, and for a
/// pane that took it over from another one.
pub const AUTO_ON: &str = "auto_mode_on";
pub const AUTO_OFF: &str = "auto_mode_off";
pub const AUTO_INHERITED: &str = "auto_mode_inherited";

/// Why auto mode of a pane ended, as `allowed_by` of [`AUTO_OFF`] says it.
/// Nothing: the user switched it off. The pane it had taken it over from is
/// named by its number ([`FROM_PANE`]).
pub const AUTO_ENDS: [&str; 6] = [
    "pane_isolated",
    "pane_closed",
    "ssh_switched_off",
    "vault_locked",
    "run_ended",
    "by_client",
];

/// Whether a pane on this machine has auto mode only if its program runs
/// in a box (`docs/SPEC.md`, "Automodus eines Panes", "Die Box"). Off until
/// the box is checked and on by default: the owner's decision of 30
/// December 2026. A pane on an SSH host has no box of Mimir's, and this
/// never asks for one there.
///
/// Switching it on is this line and [`Gate::box_suffices`], which has to
/// ask the runtime of the pane then; as it stands it would refuse every
/// pane on this machine, which fails closed.
pub const AUTO_NEEDS_BOX: bool = false;

/// How many panes the last end is remembered of, for the window to say.
const ENDS_KEPT: usize = 64;

/// What a client is told whose call auto mode let through and does not any
/// more.
const AUTO_ENDED: &str = "Nothing was sent: auto mode of this pane ended, or the pane changed, \
    before this call was carried out. Call again; Mimir asks the user then.";

/// Why auto mode of a pane ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoEnd {
    /// The user switched it off.
    User,
    /// It ended in the pane it had been taken over from.
    Origin(u64),
    Isolated,
    Closed,
    /// The developer mode or its switch SSH went off.
    Ssh,
    /// The vault was locked.
    Vault,
    /// Mimir ended.
    Run,
    /// A client ended it (`Tool::EndAutoMode`).
    Client,
}

impl AutoEnd {
    /// What `allowed_by` of the entry says.
    fn said(self) -> Option<String> {
        let word = match self {
            AutoEnd::User => return None,
            AutoEnd::Origin(pane) => return Some(format!("{FROM_PANE}{pane}")),
            AutoEnd::Isolated => AUTO_ENDS[0],
            AutoEnd::Closed => AUTO_ENDS[1],
            AutoEnd::Ssh => AUTO_ENDS[2],
            AutoEnd::Vault => AUTO_ENDS[3],
            AutoEnd::Run => AUTO_ENDS[4],
            AutoEnd::Client => AUTO_ENDS[5],
        };
        Some(word.to_owned())
    }
}

/// Auto mode of one pane.
#[derive(Debug, Clone)]
pub(super) struct Auto {
    site: PaneSite,
    /// The pane it was taken over from; `None` where the user said yes for
    /// this very pane.
    from: Option<u64>,
    start: Start,
    /// It is in auto mode because the user's one switch is on ([`open`]),
    /// and leaves it with that switch. Such a pane on an SSH host does not
    /// hang on the developer mode.
    open: bool,
}

/// What the gate keeps of auto mode.
#[derive(Debug, Default)]
pub(super) struct AutoPanes {
    on: std::collections::BTreeMap<u64, Auto>,
    /// The panes clients opened whose auto mode is not settled yet.
    births: std::collections::BTreeMap<u64, Born>,
    /// The questions that stand without their call, and the yeses that wait
    /// for one ([`asked`]).
    asked: Vec<Question>,
    /// The number of the last of them.
    last_asked: u64,
    /// Ends the log has not been told of yet ([`Gate::log_auto_ends`]).
    unlogged: Vec<(u64, AutoEnd)>,
    /// The user's one switch is on ([`open`]).
    open: bool,
    /// What the yes to it switched on beside it, for its end ([`given`]).
    given: Given,
    /// The same of a yes whose switch did not go on yet.
    beside: Option<Given>,
    /// Levels that are to be taken on the machine again
    /// ([`Gate::take_owed_levels`]).
    owed_levels: Vec<Level>,
    /// What is written down of that debt, for a run that ends without a
    /// word ([`debt`]).
    debt: debt::Debt,
    /// What lets the texts for agents go in that are on their way, by pane
    /// ([`talking`]).
    permits: Vec<(u64, TalkPermit)>,
    /// The panes in which auto mode ended by a no of its own since the
    /// switch went on: it does not take them again.
    declined: BTreeSet<u64>,
    /// Ends of the switch the log has not been told of yet.
    open_unlogged: Vec<AutoEnd>,
    /// What clients typed into which pane while the switch is on
    /// ([`talking`]).
    typing: std::collections::BTreeMap<u64, Typing>,
    /// The pause of [`talking`], where a test set it.
    talk_pause: Option<std::time::Duration>,
    /// How it ended last in a pane, for the window to say.
    ended: std::collections::BTreeMap<u64, AutoEnd>,
}

impl State {
    /// Ends auto mode of a pane, and of every pane that took it over from it
    /// or from one of those. The one way it ends: in memory, at once, with
    /// the entries owed to the log. Nothing is opened or taken over from it
    /// any more, no yes to a command waits in it, and a text for its agent
    /// that is on its way gets no further.
    pub(super) fn end_auto(&mut self, pane: u64, why: AutoEnd) {
        self.auto.births.remove(&pane);
        let mut going = vec![(pane, why)];
        while let Some((pane, why)) = going.pop() {
            self.void_questions_in(pane);
            self.end_talks(|of| of == pane);
            let auto = &mut self.auto;
            for born in auto.births.values_mut() {
                born.gives_up(pane);
            }
            if auto.on.remove(&pane).is_none() {
                continue;
            }
            auto.unlogged.push((pane, why));
            auto.ended.insert(pane, why);
            while auto.ended.len() > ENDS_KEPT {
                auto.ended.pop_first();
            }
            let heirs = auto.on.iter().filter(|(_, heir)| heir.from == Some(pane));
            going.extend(heirs.map(|(heir, _)| (*heir, AutoEnd::Origin(pane))));
        }
    }

    /// Ends it in every pane that fits.
    fn end_auto_where(&mut self, why: AutoEnd, fits: impl Fn(&Auto) -> bool) {
        let panes: Vec<u64> = self
            .auto
            .on
            .iter()
            .filter(|(_, auto)| fits(auto))
            .map(|(pane, _)| *pane)
            .collect();
        for pane in panes {
            self.end_auto(pane, why);
        }
    }

    /// The user ends it everywhere: in every pane that has it, and for every
    /// pane that was still to take it over.
    pub(super) fn end_all_auto(&mut self) {
        // The user's one switch first: nothing takes a pane again behind
        // this.
        self.end_open(AutoEnd::User);
        self.end_auto_where(AutoEnd::User, |_| true);
        self.auto.births.clear();
    }

    /// The developer mode or its switch SSH went off, in whichever window.
    /// A pane that is open by the user's one switch does not hang on it.
    pub(super) fn end_ssh_auto(&mut self) {
        self.end_auto_where(AutoEnd::Ssh, |auto| {
            auto.site != PaneSite::Local && !auto.open
        });
    }

    /// Whether the user switched it on in this pane and nothing ended it.
    pub(super) fn has_auto(&self, pane: u64) -> bool {
        self.auto.on.contains_key(&pane)
    }

    fn has_auto_here(&self, pane: u64) -> bool {
        let auto = self.auto.on.get(&pane);
        auto.is_some_and(|auto| auto.site == PaneSite::Local)
    }
}

impl Gate {
    /// Switches auto mode in a pane, as the user did in the window. `site`
    /// says where the pane runs. Returns whether the pane is in auto mode
    /// afterwards.
    ///
    /// On only with the user's confirmation ([`Gate::begin_ticketed`]; this
    /// plain way in refuses it), for a pane that is not isolated, not kept
    /// back and not closed, on an SSH host only while the developer mode
    /// with its switch SSH is on, and only after its entry in the log. Off
    /// always holds, at once, whatever the vault says.
    pub fn set_auto_mode(&self, pane: u64, site: PaneSite, on: bool) -> bool {
        self.finish(self.begin(UserChange::AutoMode { pane, site, on }))
    }

    /// Switches auto mode on, for a change that was begun when `seen`
    /// takings had been.
    pub(super) fn switch_auto_on(&self, pane: u64, site: PaneSite, seen: Seen) -> bool {
        let _turn = self.switching();
        if self.yes_waits_for_vault() {
            return false;
        }
        if self.auto_mode(pane) {
            return true;
        }
        // While the user's one switch is on, a yes to one pane makes it an
        // open one like the others: it ends with the switch, and a pane on
        // an SSH host does not hang on the developer mode.
        let by_open = self.open_mode();
        if !self.may_have_auto(pane, site, by_open, None) {
            self.pane_refuses(pane, site);
            return false;
        }
        // No auto mode without its entry in the log; the state is not
        // locked while the log is waited for.
        if !self.is_logged(self.audit.record(&self.pane_entry(pane, AUTO_ON))) {
            return false;
        }
        // Looked at again and set in the same look: an isolation or the end
        // of the developer mode may have come in between, and nothing goes
        // on if the user took anything away since.
        let auto = Auto {
            site,
            from: None,
            start: Start::NotLooked,
            open: by_open,
        };
        let set = self.gives(seen, |_| {
            // The switch may have gone off since: then this is no pane of
            // its own on an SSH host either.
            let still = !by_open || self.state().is_open();
            still && self.may_have_auto(pane, site, by_open, Some(auto))
        });
        if set != Some(true) {
            self.pane_refuses(pane, site);
            self.audit.record_or_count(&self.pane_entry(pane, AUTO_OFF));
            return false;
        }
        self.auto_mode(pane)
    }

    /// Whether a pane may be in auto mode as things stand. With `set` it is
    /// when this returns `true`. `by_open`: because the user's one switch is
    /// on, which names the panes on SSH hosts itself.
    fn may_have_auto(&self, pane: u64, site: PaneSite, by_open: bool, set: Option<Auto>) -> bool {
        // Read before the state is looked at, never with it locked.
        let ssh_free = self.developer().ssh_free();
        let withheld = self.withheld_panes();
        let boxed = self.box_suffices(pane);
        let locked = self.rights_wait_for_vault();
        let mut state = self.state();
        // A session that is known says itself where it runs.
        let site = state.sessions.get(&pane).map_or(site, PaneSession::site);
        let may = !locked
            && !state.isolated.contains(&pane)
            && !state.lacks(pane)
            && !withheld.contains(&pane)
            && !state.closed.contains(&pane)
            && (site == PaneSite::Local || ssh_free || by_open)
            && (site != PaneSite::Local || boxed);
        if let (true, Some(auto)) = (may, set) {
            state.auto.births.remove(&pane);
            state.auto.declined.remove(&pane);
            state.auto.ended.remove(&pane);
            state.auto.on.insert(pane, Auto { site, ..auto });
        }
        may
    }

    /// Whether the runtime of a pane on this machine is enough for auto
    /// mode ([`AUTO_NEEDS_BOX`]).
    fn box_suffices(&self, _pane: u64) -> bool {
        !AUTO_NEEDS_BOX
    }

    /// Writes into the log what ended since this was last asked, and only
    /// that: what the end of the switch owes the register is
    /// [`Gate::take_owed_levels`]. An end
    /// holds whether its entry can be written or not; one that cannot is
    /// counted. May wait: for the thread that finishes the user's changes.
    pub fn log_auto_ends(&self) {
        let ends = std::mem::take(&mut self.state().auto.unlogged);
        for (pane, why) in ends {
            self.audit.record_or_count(&self.end_entry_of(pane, why));
        }
        for entry in self.open_ends() {
            self.audit.record_or_count(&entry);
        }
    }

    /// The same away from the threads of the core, for a call of a client.
    pub(super) async fn note_auto_ends(&self) {
        let ends = std::mem::take(&mut self.state().auto.unlogged);
        for (pane, why) in ends {
            open_call::note(Arc::clone(&self.audit), self.end_entry_of(pane, why)).await;
        }
        for entry in self.open_ends() {
            open_call::note(Arc::clone(&self.audit), entry).await;
        }
    }

    fn end_entry_of(&self, pane: u64, why: AutoEnd) -> AuditEntry {
        AuditEntry {
            allowed_by: why.said(),
            ..self.pane_entry(pane, AUTO_OFF)
        }
    }

    /// The vault has just been locked: auto mode ends in every pane, and
    /// does not come back when it is opened. Never waits; the entries are
    /// written by [`Gate::log_auto_ends`]. A look at auto mode while the
    /// vault is locked ends it as well.
    pub fn vault_was_locked(&self) {
        let mut state = self.state();
        state.end_open(AutoEnd::Vault);
        state.end_auto_where(AutoEnd::Vault, |_| true);
        // A yes from before that still waits for its turn is void as well,
        // also where the vault is open again by then.
        state.took_away().stays_here();
        drop(state);
        self.ring();
    }

    /// Mimir ends in order: every auto mode that is left gets its entry.
    /// May wait for the log.
    pub fn end_auto_with_the_run(&self) {
        {
            let mut state = self.state();
            state.end_open(AutoEnd::Run);
            state.end_auto_where(AutoEnd::Run, |_| true);
        }
        self.take_owed_levels();
        self.log_auto_ends();
    }

    /// A client ends auto mode of a pane (`Tool::EndAutoMode`): a no is
    /// welcome from anybody.
    pub(super) async fn end_auto_for_client(&self, pane: u64) {
        {
            let mut state = self.state();
            state.end_auto(pane, AutoEnd::Client);
            // A no that the next look of the window does not take back.
            state.declines_open(pane);
        }
        self.ring();
        self.note_auto_ends().await;
    }

    /// Whether this pane is in auto mode right now.
    pub fn auto_mode(&self, pane: u64) -> bool {
        self.auto_mode_panes().contains(&pane)
    }

    /// The panes in auto mode right now; never one that is kept from
    /// clients. Where the vault is there and not open, or the switch SSH is
    /// off, what hangs on it ends here, if nothing ended it before.
    pub fn auto_mode_panes(&self) -> BTreeSet<u64> {
        if self.state().auto.on.is_empty() {
            return BTreeSet::new();
        }
        if self.rights_wait_for_vault() {
            let mut state = self.state();
            state.end_open(AutoEnd::Vault);
            state.end_auto_where(AutoEnd::Vault, |_| true);
            return BTreeSet::new();
        }
        let ssh_free = self.developer().ssh_free();
        let withheld = self.hidden_panes();
        let mut state = self.state();
        if !ssh_free {
            state.end_ssh_auto();
        }
        let panes = state.auto.on.keys().copied();
        panes
            .filter(|pane| {
                !state.isolated.contains(pane) && !state.lacks(*pane) && !withheld.contains(pane)
            })
            .collect()
    }

    /// Every pane it is switched on in, for the marks of the window. Not for
    /// "all off", which is a no also where there is none
    /// ([`UserChange::AutoModeAllOff`]).
    pub fn auto_switched(&self) -> Vec<u64> {
        self.state().auto.on.keys().copied().collect()
    }

    /// How it ended last in each pane, for the window to say.
    pub fn auto_ended(&self) -> std::collections::BTreeMap<u64, AutoEnd> {
        self.state().auto.ended.clone()
    }

    /// The panes in auto mode as a client is told it: none while the
    /// approvals rest.
    pub(super) fn auto_for_clients(&self) -> BTreeSet<u64> {
        if self.standing_counts() {
            self.auto_mode_panes()
        } else {
            BTreeSet::new()
        }
    }

    /// What lets a command through in a pane in auto mode: [`PANE_AUTO`],
    /// if the judge found nothing of its hard list in it (`free`) and the
    /// pane is in auto mode now.
    pub(super) fn auto_lets(&self, pane: u64, free: bool) -> Option<String> {
        (free && self.auto_mode(pane)).then(|| PANE_AUTO.to_owned())
    }

    /// Right before a command is carried out that auto mode let through: it
    /// is judged once more, from where the shell stands now, and then auto
    /// mode is looked at. Since it was decided the log was written, which may
    /// wait for another Mimir, and the user may have said no.
    pub(super) async fn auto_still_lets(
        &self,
        connection: u64,
        tool: &Tool,
    ) -> Result<(), Refusal> {
        let is_free = self
            .judge(tool)
            .await?
            .is_some_and(|judged| judged.auto_free);
        // The hosts were asked meanwhile: access and the levels too.
        self.check_call(connection, tool).await?;
        // Last, with nothing waited for behind it.
        let holds = is_free
            && self.standing_counts()
            && tool
                .pane()
                .is_some_and(|pane| !self.state().is_in_doubt(pane) && self.auto_mode(pane));
        if holds {
            Ok(())
        } else {
            Err(fixed(RefusalCode::Invalid, AUTO_ENDED))
        }
    }
}

/// How `allowed_by` names the pane an auto mode was taken over from, or
/// ended with.
pub const FROM_PANE: &str = "from_pane:";

/// Whether `allowed_by` names a pane so.
pub fn names_from_pane(by: &str) -> bool {
    by.strip_prefix(FROM_PANE)
        .is_some_and(|pane| !pane.is_empty() && pane.parse::<u64>().is_ok())
}
