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
//! - It lives in memory, for this run: no entry, no seal, nothing a restart
//!   or another window finds.
//! - It ends where the state is changed, before anything is written
//!   ([`State::end_auto`]): at the click of the user, where the pane is
//!   isolated or closed, and where a look finds the vault locked or, for a
//!   pane on an SSH host, the switch SSH gone. It never rests and comes back.
//!   Every end takes the panes along that took it over from this one, and
//!   each gets its entry with the reason ([`AUTO_OFF`], [`AutoEnd`]).
//! - It raises no level, counts only while the standing approvals count,
//!   and lifts nothing for an isolated pane: all of that is asked before
//!   it is.
//! - What it let through is judged once more right before it is carried out
//!   ([`Gate::auto_still_lets`]).
//!
//! Where a command stands is asked of the system of the pane's host
//! ([`Gate::stands`]), and "below" counts only while the shell is in the
//! directory it was in at the first look or below it.
//!
//! A pane a client opens on this machine out of a pane that is in auto mode
//! at that moment takes it over ([`Gate::inherit_auto_mode`],
//! [`AUTO_INHERITED`]). Which pane that is the gate finds out itself
//! ([`Gate::born_from`]): the one the client runs in, or else the one it
//! named. Every other pane a client opens while some pane is in auto mode is
//! offered to the user once ([`Gate::auto_births`]).
//!
//! [`Widening::AutoMode`]: super::Widening::AutoMode

use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use mimir_proto::control::{RefusalCode, Tool, THIS_MACHINE};
use mimir_proto::hidden::is_hidden;
use tokio::time::{sleep_until, timeout, Instant};

use super::at_click::Seen;
use super::{
    fixed, open_call, standing_line, Gate, PaneSession, PaneSite, Record, Refusal, State,
    UserChange,
};
use crate::audit::AuditEntry;
use crate::command::{self, Ground, Place};
use crate::guard::is_directory;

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

/// How long the answer to a client that opened a pane waits for the pane to
/// take auto mode over.
const BIRTH_PATIENCE: Duration = Duration::from_secs(2);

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
}

/// The directory the shell stood in at the first look since auto mode began.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Start {
    NotLooked,
    At(String),
    /// Nobody could say it then, so nobody knows whether the shell has left
    /// it since.
    Unknown,
}

/// How a pane a client opened came to be, until it is settled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Born {
    /// The pane it takes auto mode over from: one that was in auto mode at
    /// the opening and runs on this machine, as this one does.
    from: Option<u64>,
    /// It runs on this machine.
    local: bool,
}

/// What the gate keeps of auto mode.
#[derive(Debug, Default)]
pub(super) struct AutoPanes {
    on: std::collections::BTreeMap<u64, Auto>,
    /// The panes clients opened whose auto mode is not settled yet.
    births: std::collections::BTreeMap<u64, Born>,
    /// Ends the log has not been told of yet ([`Gate::log_auto_ends`]).
    unlogged: Vec<(u64, AutoEnd)>,
    /// How it ended last in a pane, for the window to say.
    ended: std::collections::BTreeMap<u64, AutoEnd>,
}

/// What the window does about the panes clients opened
/// ([`Gate::auto_births`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutoBirths {
    /// These take auto mode over: the window calls
    /// [`Gate::inherit_auto_mode`] for each.
    pub inherit: Vec<u64>,
    /// For these the user is asked once.
    pub offer: Vec<u64>,
    /// For these a yes could come to nothing: a pane on an SSH host without
    /// the switch SSH. The window says so once and asks nothing.
    pub barred: Vec<u64>,
}

/// Where the shell of a pane stands, as the system says it.
#[derive(Debug, Default)]
pub(super) struct Stands {
    pub(super) directory: Option<String>,
    pub(super) homes: Vec<String>,
    /// The pane is in auto mode and has not left the directory it began in.
    pub(super) sure: bool,
}

impl Stands {
    /// The same as the judge takes it; `homes` are those of this.
    pub(super) fn ground<'a>(&'a self, homes: &'a [&'a str]) -> Ground<'a> {
        Ground {
            place: Place {
                directory: self.directory.as_deref(),
                homes,
                hook: None,
            },
            sure: self.sure,
        }
    }
}

impl State {
    /// A client opened this pane: kept until the window settled what
    /// becomes of it, or the pane is closed. It takes nothing over from a
    /// pane whose auto mode ended while it was opened.
    pub(super) fn born(&mut self, pane: u64, born: Born) {
        if !self.closed.contains(&pane) && !self.auto.on.contains_key(&pane) {
            let from = born.from.filter(|from| self.auto.on.contains_key(from));
            self.auto.births.insert(pane, Born { from, ..born });
        }
    }

    /// Ends auto mode of a pane, and of every pane that took it over from it
    /// or from one of those. The one way it ends: in memory, at once, with
    /// the entries owed to the log. Nothing is opened or taken over from it
    /// any more.
    pub(super) fn end_auto(&mut self, pane: u64, why: AutoEnd) {
        let auto = &mut self.auto;
        auto.births.remove(&pane);
        let mut going = vec![(pane, why)];
        while let Some((pane, why)) = going.pop() {
            for born in auto.births.values_mut() {
                born.from = born.from.filter(|from| *from != pane);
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

    /// The developer mode or its switch SSH went off, in whichever window.
    pub(super) fn end_ssh_auto(&mut self) {
        self.end_auto_where(AutoEnd::Ssh, |auto| auto.site != PaneSite::Local);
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
        if !self.may_have_auto(pane, site, None) {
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
        };
        let set = self.gives(seen, |_| self.may_have_auto(pane, site, Some(auto)));
        if set != Some(true) {
            self.pane_refuses(pane, site);
            self.audit.record_or_count(&self.pane_entry(pane, AUTO_OFF));
            return false;
        }
        self.auto_mode(pane)
    }

    /// Whether a pane may be in auto mode as things stand. With `set` it is
    /// when this returns `true`.
    fn may_have_auto(&self, pane: u64, site: PaneSite, set: Option<Auto>) -> bool {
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
            && (site == PaneSite::Local || ssh_free)
            && (site != PaneSite::Local || boxed);
        if let (true, Some(auto)) = (may, set) {
            state.auto.births.remove(&pane);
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

    /// Writes into the log what ended since this was last asked. An end
    /// holds whether its entry can be written or not; one that cannot is
    /// counted. May wait: for the thread that finishes the user's changes.
    pub fn log_auto_ends(&self) {
        let ends = std::mem::take(&mut self.state().auto.unlogged);
        for (pane, why) in ends {
            self.audit.record_or_count(&self.end_entry_of(pane, why));
        }
    }

    /// The same away from the threads of the core, for a call of a client.
    async fn note_auto_ends(&self) {
        let ends = std::mem::take(&mut self.state().auto.unlogged);
        for (pane, why) in ends {
            open_call::note(Arc::clone(&self.audit), self.end_entry_of(pane, why)).await;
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
        self.state().end_auto_where(AutoEnd::Vault, |_| true);
        self.ring();
    }

    /// Mimir ends in order: every auto mode that is left gets its entry.
    /// May wait for the log.
    pub fn end_auto_with_the_run(&self) {
        self.state().end_auto_where(AutoEnd::Run, |_| true);
        self.log_auto_ends();
    }

    /// A client ends auto mode of a pane (`Tool::EndAutoMode`): a no is
    /// welcome from anybody.
    pub(super) async fn end_auto_for_client(&self, pane: u64) {
        self.state().end_auto(pane, AutoEnd::Client);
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
            self.state().end_auto_where(AutoEnd::Vault, |_| true);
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

    /// Every pane it is switched on in, for "all off".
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

    /// Right before a call is carried out that auto mode let through: it is
    /// judged once more, from where the shell stands now, and then auto mode
    /// is looked at. Since it was decided the log was written, which may
    /// wait for another Mimir, and the user may have said no.
    pub(super) async fn auto_still_lets(
        &self,
        connection: u64,
        tool: &Tool,
        line: Option<&str>,
    ) -> Result<(), Refusal> {
        let judged = self.judge(tool).await?;
        let is_free = judged
            .is_some_and(|judged| judged.auto_free && judged.line.as_deref() == line);
        // The hosts were asked meanwhile: access and the levels too.
        self.check_call(connection, tool).await?;
        // Last, with nothing waited for behind it.
        let holds = is_free
            && self.standing_counts()
            && tool.pane().is_some_and(|pane| self.auto_mode(pane));
        if holds {
            Ok(())
        } else {
            Err(fixed(RefusalCode::Invalid, AUTO_ENDED))
        }
    }

    /// Whether Enter runs a line in this pane that auto mode may let run: the
    /// shell waits at its prompt, the line at the cursor was read whole, and
    /// no reading of it holds anything of the judge's hard list.
    pub(super) async fn enter_is_free(
        &self,
        pane: u64,
        line: &str,
        own: &[Vec<String>],
    ) -> bool {
        if !self.state().has_auto(pane) {
            return false;
        }
        let (line, is_cut) = standing_line::uncut(line);
        if is_cut || line.chars().any(is_hidden) {
            return false;
        }
        let patience = self.state().remotes_patience;
        let waits = timeout(patience, self.executor.shell_waits(pane))
            .await
            .ok()
            .flatten();
        if waits != Some(true) {
            return false;
        }
        let stands = self.stands(pane).await;
        let homes: Vec<&str> = stands.homes.iter().map(String::as_str).collect();
        command::auto_limits_shown(line, own, &stands.ground(&homes)).is_empty()
    }

    /// Where the shell of a pane stands, as the system of its host says it.
    /// What a program in the pane says of it counts for nothing.
    pub(super) async fn stands(&self, pane: u64) -> Stands {
        let patience = self.state().remotes_patience;
        let told = timeout(patience, self.executor.shell_place(pane))
            .await
            .ok()
            .flatten();
        let (directory, homes) = match told {
            Some((directory, homes)) => (Some(directory), homes),
            None => (None, Vec::new()),
        };
        let directory = directory.filter(|directory| is_directory(directory));
        let homes = homes.into_iter().filter(|home| is_directory(home)).collect();
        let sure = self.has_not_left(pane, directory.as_deref());
        Stands {
            directory,
            homes,
            sure,
        }
    }

    /// Whether the shell is in the directory it was in at the first look
    /// since auto mode began, or below it. The first look keeps it.
    fn has_not_left(&self, pane: u64, directory: Option<&str>) -> bool {
        let mut state = self.state();
        let Some(auto) = state.auto.on.get_mut(&pane) else {
            return false;
        };
        let Some(directory) = directory else {
            if auto.start == Start::NotLooked {
                auto.start = Start::Unknown;
            }
            return false;
        };
        match &auto.start {
            Start::NotLooked => {
                auto.start = Start::At(directory.to_owned());
                true
            }
            Start::At(start) => directory
                .strip_prefix(start.trim_end_matches('/'))
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/')),
            Start::Unknown => false,
        }
    }

    /// What a pane this call opens takes over, asked before it is opened: the
    /// pane it comes from, if that is in auto mode at this moment and both
    /// run on this machine. The pane the client itself runs in comes first,
    /// as the system says it of the process at the other end of the
    /// connection; else the pane the call names. On an SSH host nothing says
    /// in which pane a client runs, so nothing is taken over there.
    pub(super) async fn born_from(&self, record: &Record, tool: &Tool) -> Born {
        let beside = match tool {
            Tool::OpenPane { beside, .. } => *beside,
            Tool::OpenHostSession { profile, .. } => {
                return Born {
                    from: None,
                    local: profile == THIS_MACHINE,
                }
            }
            _ => return Born::default(),
        };
        let nothing = Born {
            from: None,
            local: true,
        };
        if self.auto_mode_panes().is_empty() {
            return nothing;
        }
        let peer = self.state().clients.number_of(record.connection);
        let own = match peer {
            Some(number) => {
                let patience = self.state().remotes_patience;
                timeout(patience, self.executor.pane_of_process(number))
                    .await
                    .ok()
                    .flatten()
            }
            None => None,
        };
        let on = self.auto_mode_panes();
        let state = self.state();
        let gives = |pane: &u64| on.contains(pane) && state.has_auto_here(*pane);
        Born {
            from: own.filter(gives).or(beside.filter(gives)),
            local: true,
        }
    }

    /// The panes clients opened that are not settled yet: which take auto
    /// mode over, about which the user is asked, and for which no yes could
    /// come to anything. With no pane in auto mode nothing is offered and
    /// the births are forgotten.
    pub fn auto_births(&self) -> AutoBirths {
        let on = self.auto_mode_panes();
        let ssh_free = self.developer().ssh_free();
        let mut state = self.state();
        if on.is_empty() {
            state.auto.births.clear();
            return AutoBirths::default();
        }
        let mut births = AutoBirths::default();
        let hidden = state.hidden();
        for (pane, born) in &state.auto.births {
            if hidden.contains(pane) {
                continue;
            }
            let of_session = state.sessions.get(pane).map(PaneSession::site);
            let is_local = of_session.map_or(born.local, |site| site == PaneSite::Local);
            if is_local && born.from.is_some_and(|from| on.contains(&from)) {
                births.inherit.push(*pane);
            } else if is_local || ssh_free {
                births.offer.push(*pane);
            } else {
                births.barred.push(*pane);
            }
        }
        births
    }

    /// The window asked the user about this pane, or said why it does not:
    /// it is not offered again.
    pub fn auto_offer_settled(&self, pane: u64) {
        self.state().auto.births.remove(&pane);
    }

    /// Lets a pane a client opened take auto mode over from the pane it came
    /// from. The window says when; whether it may, and from which pane, is
    /// what the gate itself recorded at the opening ([`Gate::born_from`]).
    /// The entry in the log names that pane, and comes first. `true` if the
    /// pane is in auto mode afterwards.
    pub fn inherit_auto_mode(&self, pane: u64) -> bool {
        let _turn = self.switching();
        if !self.auto_births().inherit.contains(&pane) {
            return false;
        }
        let (from, seen) = {
            let state = self.state();
            let from = state.auto.births.get(&pane).and_then(|born| born.from);
            (from, state.seen())
        };
        let Some(from) = from else {
            return false;
        };
        if !self.may_have_auto(pane, PaneSite::Local, None) {
            return false;
        }
        let entry = AuditEntry {
            allowed_by: Some(format!("{FROM_PANE}{from}")),
            ..self.pane_entry(pane, AUTO_INHERITED)
        };
        if !self.is_logged(self.audit.record(&entry)) {
            return false;
        }
        // The pane it comes from is looked at once more, in the same turn
        // that sets it: its auto mode may have ended meanwhile.
        let auto = Auto {
            site: PaneSite::Local,
            from: Some(from),
            start: Start::NotLooked,
        };
        let set = self.gives(seen, |_| {
            self.auto_births().inherit.contains(&pane)
                && self.may_have_auto(pane, PaneSite::Local, Some(auto))
        });
        // And once more behind it: an end that came in between did not find
        // this pane among those that took it over.
        if set == Some(true) && !self.state().has_auto_here(from) {
            self.state().end_auto(pane, AutoEnd::Origin(from));
            self.log_auto_ends();
            return false;
        }
        if set != Some(true) {
            let end = self.end_entry_of(pane, AutoEnd::Origin(from));
            self.audit.record_or_count(&end);
            return false;
        }
        self.ring();
        self.auto_mode(pane)
    }

    /// Whether a pane a client has just opened is in auto mode, for the
    /// answer: one that takes it over is waited for, for a moment.
    pub(super) async fn is_born_auto(&self, pane: u64) -> bool {
        let mut bell = self.agents.subscribe();
        let deadline = Instant::now() + BIRTH_PATIENCE;
        loop {
            drop(bell.borrow_and_update());
            let is_awaited = self
                .state()
                .auto
                .births
                .get(&pane)
                .is_some_and(|born| born.from.is_some());
            if !is_awaited {
                break;
            }
            tokio::select! {
                rung = bell.changed() => {
                    if rung.is_err() {
                        break;
                    }
                }
                () = sleep_until(deadline) => break,
            }
        }
        self.auto_for_clients().contains(&pane)
    }

    /// Whether the checking hook of an agent in this pane may leave out what
    /// auto mode leaves out: as for a command of a client, not while the
    /// approvals rest.
    pub fn auto_for_hooks(&self, pane: u64) -> bool {
        self.standing_counts() && self.auto_mode(pane)
    }
}

/// The gate of this process, for the checking hook of agents, which is
/// answered where no gate is: set once, by the program that has both.
static OF_PROCESS: OnceLock<Weak<Gate>> = OnceLock::new();

/// Has the checking hook of this process ask this gate which panes are in
/// auto mode; only the first call counts.
pub fn use_gate_for_hooks(gate: &Arc<Gate>) {
    let _ = OF_PROCESS.set(Arc::downgrade(gate));
}

/// Whether the gate of this process has the pane in auto mode for hooks.
/// Without a gate no pane is.
pub(crate) fn hooks_may_leave_out(pane: u64) -> bool {
    OF_PROCESS
        .get()
        .and_then(Weak::upgrade)
        .is_some_and(|gate| gate.auto_for_hooks(pane))
}

/// How `allowed_by` names the pane an auto mode was taken over from, or
/// ended with.
pub const FROM_PANE: &str = "from_pane:";

/// Whether `allowed_by` names a pane so.
pub fn names_from_pane(by: &str) -> bool {
    by.strip_prefix(FROM_PANE)
        .is_some_and(|pane| !pane.is_empty() && pane.parse::<u64>().is_ok())
}
