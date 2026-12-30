//! Applying a settings preset (`docs/SPEC.md`, "Einstellungsvorlagen",
//! "Anwenden"): the switches of the program for [`crate::presets::apply`],
//! which has the order and the rules.
//!
//! Three steps, each a call of the window's:
//!
//! 1. [`Gate::begin_preset`], at the click: what gets stricter in the gate
//!    holds when it returns, whatever the vault and the log say.
//! 2. [`Gate::finish_preset`], on the thread that may wait: the log, what the
//!    core of the sessions keeps ([`CoreSide`]), and the question. If a part of
//!    the stricter side does not last nothing is asked, so nothing opens.
//! 3. [`Gate::open_preset`], after the user's one yes: the ticket for the whole
//!    list ([`Gate::ask_to_widen_all`]), and everything on it in one turn at
//!    the disk, or nothing.
//!
//! # The order of the third step
//!
//! A change of the developer mode that has it end at the next start counts as a
//! taking and voids every yes before it, so the list cannot go through the
//! ordinary changes one after the other. [`Opener`] writes it itself, inside
//! one turn: the developer mode first, which ends with the run in any case;
//! then everything the register says, in one write; the levels of the run last,
//! which are memory and cannot fail. A program that ends in between leaves
//! nothing open that was not open before.
//!
//! Only the window calls this. There is no tool for it, and there must never be
//! one: no client applies a preset, whatever it would change.

use super::machine::Look;
use super::presets::unsaid_end;
use super::{
    live_value, stored_developer, AnswerWay, Begun, Clicked, DeveloperMode, DeveloperSwitch, Gate,
    StandingList, Ticket, UserChange, VoidReason, Widening, WideningRefused, Yes, DEVELOPER_KIND,
};
use crate::limits::register::Moment;
use crate::limits::MachineItem;
use crate::presets::apply::{narrow, open, Next, Opened, Question, Switches, Taken};
use crate::presets::plan::{Gives, HookEntry, Narrowing, Opening, Plan, Posture};
use crate::presets::{ActiveValue, Developer, Preset, PresetId, Standing, ACTIVE_KIND};
use crate::seal::{HowKept, Reading};
use crate::store::Store;
use mimir_proto::control::Level;
use mimir_proto::{RecordLevel, VaultAutoLock};

/// The words of the log (`crate::audit::PRESET_ACTIONS`). Each entry says which
/// preset, by its id.
pub const PRESET_APPLIED: &str = "preset_applied";
pub const PRESET_OPENED: &str = "preset_opened";
pub const PRESET_TAKEN_BACK: &str = "preset_taken_back";
pub const PRESET_PARTLY: &str = "preset_partly";
pub const PRESET_ENDED: &str = "preset_ended";

/// The two switches the core of the sessions keeps. Each is asked on the thread
/// that may wait, and answers `true` once the choice is kept.
pub trait CoreSide {
    /// The record of this machine is on from now on ("what was done").
    fn record_on(&self) -> bool;
    /// The vault locks itself after this time.
    fn vault_locks_within(&self, time: VaultAutoLock) -> bool;
}

/// What the page showed when the user clicked "Apply".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetShown {
    pub id: PresetId,
    pub preset: Preset,
    pub plan: Plan,
    /// The approvals it said would count again.
    pub comes_back: StandingList,
    pub hook_entry: HookEntry,
}

/// The preset does not count, or says something else than the page showed.
/// Nothing was changed, not even what it restricts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotNarrowed;

/// The first step was done; the second has to follow.
#[derive(Debug)]
#[must_use = "what was begun has to be finished"]
pub struct NarrowingBegun {
    shown: PresetShown,
    taken: Vec<(Narrowing, Taken)>,
    /// The switches of the developer mode the click took.
    developer: Vec<Narrowing>,
    changes: Vec<Begun>,
}

/// What the user is asked, and the list for the ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskedAbout {
    pub id: PresetId,
    pub opens: Vec<Opening>,
    /// The same as the gate wants it asked ([`Gate::ask_to_widen_all`]).
    pub widenings: Vec<Widening>,
}

/// What comes after the stricter part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetNext {
    /// Nothing opens: the preset is in force.
    Done,
    /// This opens with a yes to all of it.
    Ask(AskedAbout),
    /// Something changed since the page was drawn: it is to be compared anew.
    ShowAgain,
    /// Nothing can be opened now.
    NotNow(Gives),
    /// A part of the stricter side does not last, so nothing opens beside it.
    NotAllTaken,
    /// The log took no entry: nothing opens.
    NotLogged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetNarrowed {
    /// Everything that was taken away, and how long it holds.
    pub taken: Vec<(Narrowing, Taken)>,
    pub next: PresetNext,
}

/// What came of the yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetOpened {
    All,
    /// Something changed, was taken away since, or the yes was none the gate
    /// asked for. Nothing was opened.
    Overtaken,
    /// The log did not take every line of the yes. Nothing was opened.
    NotLogged,
    /// This one could not be opened, and what had been was taken back.
    Failed {
        at: Opening,
        /// What could not be taken back, or only for this run.
        left_open: Vec<Opening>,
    },
}

/// The question the gate keeps for the yes. Used up by it.
#[derive(Debug)]
pub(super) struct Asked {
    question: Question,
    about: AskedAbout,
    hook_entry: HookEntry,
}

fn taken_of(kept: HowKept) -> Taken {
    match kept {
        HowKept::ThisRunOnly => Taken::ThisRunOnly,
        HowKept::Noted | HowKept::Sealed => Taken::Kept,
    }
}

/// Whether the developer mode is as strict as this wants it.
fn is_taken(mode: DeveloperMode, what: Narrowing) -> bool {
    match what {
        Narrowing::DeveloperOff => !mode.on,
        Narrowing::DeveloperSshOff => !mode.ssh,
        Narrowing::DeveloperEndsAtStart => mode.off_at_start,
        _ => false,
    }
}

/// Every developer mode there can be.
fn every_developer_mode() -> impl Iterator<Item = DeveloperMode> {
    (0..8_u8).map(|bits| DeveloperMode {
        on: bits & 1 != 0,
        ssh: bits & 2 != 0,
        off_at_start: bits & 4 != 0,
    })
}

/// The mode without this; `None` for what is no switch of it.
fn without(mode: DeveloperMode, what: Narrowing) -> Option<DeveloperMode> {
    Some(match what {
        Narrowing::DeveloperOff => mode.with(DeveloperSwitch::Mode, false),
        Narrowing::DeveloperSshOff => mode.with(DeveloperSwitch::Ssh, false),
        Narrowing::DeveloperEndsAtStart => mode.with(DeveloperSwitch::OffAtStart, true),
        _ => return None,
    })
}

impl Gate {
    /// The user clicked "Apply" on this preset, as the page showed it. What it
    /// restricts in the gate holds when this returns: levels off for the
    /// machine, approvals at rest, the developer mode and its switches, the
    /// checking hook. Never waits for the log: for the window's own thread.
    ///
    /// One of the user's own counts only by its seal, and one that does not is
    /// not applied in part either.
    pub fn begin_preset(&self, shown: PresetShown) -> Result<NarrowingBegun, NotNarrowed> {
        if self.preset_that_counts(&shown.id) != Some(shown.preset) {
            return Err(NotNarrowed);
        }
        let wants = shown.preset;
        // A question from before is about something else by now.
        self.state().preset_asked = None;
        let mut taken = Vec::new();

        // Also what is off here already: it may be on in another window.
        let unwanted = Level::ALL.into_iter();
        let unwanted = unwanted.filter(|level| !wants.levels.allows(*level));
        let mut items: Vec<(MachineItem, Narrowing)> = unwanted
            .map(|level| (MachineItem::Level(level), Narrowing::LevelOff(level)))
            .collect();
        if wants.standing == Standing::Held {
            items.push((MachineItem::Standing, Narrowing::StandingHeld));
        }
        if !items.is_empty() {
            let named: Vec<MachineItem> = items.iter().map(|(item, _)| *item).collect();
            let kept = taken_of(self.take_on_machine(&named));
            taken.extend(items.into_iter().map(|(_, what)| (what, kept)));
        }

        let mut changes = Vec::new();
        if wants.hook_asks && !self.hook_asks() {
            let begun = self.begin(UserChange::LocalHookAsks);
            let kept = begun.click.hook_kept.unwrap_or(HowKept::ThisRunOnly);
            taken.push((Narrowing::HookAsks, taken_of(kept)));
            changes.push(begun);
        }
        // Last: where the mode has no entry yet its change writes one when it
        // is finished, and only if nothing was taken away after it was begun.
        let before = self.developer_switches();
        let most = DeveloperMode {
            on: wants.developer.is_on(),
            ssh: wants.developer == Developer::WithSsh,
            off_at_start: true,
        };
        let mode = before.at_most(most);
        // Another window may have it on, and while the vault is locked this one
        // answers from memory: what is stored is held against the preset too.
        let stored = self.store().and_then(|store| stored_developer(&store));
        let stored = stored.map_or(mode, |(_, stored)| stored);
        let mut developer = Vec::new();
        if mode != before || stored.at_most(most) != stored {
            changes.push(self.begin(UserChange::Developer(mode)));
            let all = [
                Narrowing::DeveloperSshOff,
                Narrowing::DeveloperOff,
                Narrowing::DeveloperEndsAtStart,
            ];
            let was = |what| is_taken(before, what) && is_taken(stored, what);
            let went = all.into_iter();
            developer.extend(went.filter(|what| is_taken(mode, *what) && !was(*what)));
        }
        Ok(NarrowingBegun {
            shown,
            taken,
            developer,
            changes,
        })
    }

    /// Finishes what [`Gate::begin_preset`] began: the log, the two switches of
    /// the core, whatever another window opened since, the name of the chosen
    /// preset, and what is to be asked. May wait.
    pub fn finish_preset(&self, begun: NarrowingBegun, core: &dyn CoreSide) -> PresetNarrowed {
        let NarrowingBegun {
            shown,
            mut taken,
            developer,
            changes,
        } = begun;
        // Before the lines about what changes. What gets stricter holds
        // whether the log takes it or not.
        let id = shown.id.clone();
        let logged = self.note_preset_of(PRESET_APPLIED, &id);
        for change in changes {
            self.finish(change);
        }
        // One that did not go is tried again below.
        let went = developer.into_iter();
        let went = went.map(|what| (what, self.developer_taken(what)));
        taken.extend(went.filter(|(_, how)| *how != Taken::Not));
        let mut switches = Narrower {
            gate: self,
            core,
            hook_entry: shown.hook_entry,
            at_click: taken.clone(),
            record_on: false,
            vault_lock: None,
        };
        let narrowed = narrow(&shown.preset, &shown.plan, &mut switches);
        self.log_machine_takings();
        self.or_missing(self.note_chosen_preset(&shown.id));
        for (what, how) in narrowed.taken {
            if !taken.iter().any(|(known, _)| *known == what) {
                taken.push((what, how));
            }
        }
        let lasts = taken.iter().all(|(_, how)| *how == Taken::Kept);
        let next = match narrowed.next {
            Next::Nothing if lasts => PresetNext::Done,
            Next::Nothing => PresetNext::NotAllTaken,
            Next::NotAllTaken => PresetNext::NotAllTaken,
            // Before "not now": that the stricter part does not last is what
            // the user has to know first.
            _ if !lasts => PresetNext::NotAllTaken,
            Next::NotNow(gives) => PresetNext::NotNow(gives),
            Next::ShowAgain(_) => PresetNext::ShowAgain,
            Next::Ask(_) if !logged => PresetNext::NotLogged,
            Next::Ask(question) => self.ask_about(question, shown),
        };
        // "Applied" alone would read as if all of it had worked.
        if !matches!(next, PresetNext::Done | PresetNext::Ask(_)) {
            self.or_missing(self.note_preset_of(PRESET_PARTLY, &id));
        }
        PresetNarrowed { taken, next }
    }

    /// Keeps the question for the yes and says what it is about.
    fn ask_about(&self, question: Question, shown: PresetShown) -> PresetNext {
        let opens = question.opens().to_vec();
        let opens_mode = [Opening::DeveloperOn, Opening::DeveloperSshOn];
        if opens_mode.iter().any(|what| opens.contains(what)) {
            // No switch of a pane on a host from before the mode counts with
            // it, so none is on the list.
            self.end_ssh_switches();
        }
        let comes_back = if opens.contains(&Opening::StandingCounts) {
            self.standing_list()
        } else {
            StandingList::default()
        };
        if opens.contains(&Opening::StandingCounts) && comes_back != shown.comes_back {
            return PresetNext::ShowAgain;
        }
        let widenings = opens.iter().map(|what| match what {
            Opening::StandingCounts => Widening::StandingCounts(comes_back.clone()),
            Opening::DeveloperOn => Widening::DeveloperOn,
            Opening::DeveloperSshOn => Widening::DeveloperSshOn,
            Opening::LevelOn(level) => Widening::LevelOn(*level),
        });
        let about = AskedAbout {
            id: shown.id,
            widenings: widenings.collect(),
            opens,
        };
        self.state().preset_asked = Some(Asked {
            question,
            about: about.clone(),
            hook_entry: shown.hook_entry,
        });
        PresetNext::Ask(about)
    }

    /// The user said yes at `clicked`, this way, to what this ticket asked:
    /// opens all of it or nothing, and writes into the log what came of it. May
    /// wait.
    pub fn open_preset(&self, ticket: Ticket, way: AnswerWay, clicked: Clicked) -> PresetOpened {
        let confirmed = self.confirm_widenings(ticket, way);
        let asked = self.state().preset_asked.take();
        // The grants are for this alone: used up here, whatever comes of it.
        let granted = match &confirmed {
            Ok(list) => self.use_grants(list),
            Err(_) => {
                self.list_was_refused();
                false
            }
        };
        let Some(asked) = asked else {
            self.yes_is_void(VoidReason::QuestionGone);
            return PresetOpened::Overtaken;
        };
        let id = asked.about.id.clone();
        let opened = match confirmed {
            Err(WideningRefused::NotLogged) => PresetOpened::NotLogged,
            Ok(list) if granted && list == asked.about.widenings => {
                self.open_confirmed(asked, clicked)
            }
            Ok(_) | Err(WideningRefused::NoSuchTicket | WideningRefused::TooEarly) => {
                PresetOpened::Overtaken
            }
        };
        // Where nothing before it said why.
        if opened != PresetOpened::All && !self.yes_waits_for_vault() {
            self.yes_is_void(VoidReason::Changed);
        }
        self.ring();
        let word = match &opened {
            PresetOpened::All => PRESET_OPENED,
            PresetOpened::Failed { left_open, .. } if !left_open.is_empty() => PRESET_PARTLY,
            _ => PRESET_TAKEN_BACK,
        };
        // Each thing that opened has its own line already; what was taken back
        // is closed whether the log takes this or not.
        self.or_missing(self.note_preset_of(word, &id));
        self.log_machine_takings();
        opened
    }

    /// The one step against every click: the turn at the disk is held from the
    /// question whether anything was taken since until the last write. Nothing
    /// here waits for the log. So is the turn of all windows.
    fn open_confirmed(&self, asked: Asked, clicked: Clicked) -> PresetOpened {
        let turn = self.kept_turn();
        let opened = self.yes_in_turn(clicked.seen, |yes| self.open_in_turn(asked, clicked, yes));
        drop(turn);
        self.log_of_yeses();
        opened.unwrap_or(PresetOpened::Overtaken)
    }

    fn open_in_turn(&self, asked: Asked, clicked: Clicked, yes: Yes<'_>) -> PresetOpened {
        let same = asked.about.widenings.iter().all(|what| match what {
            Widening::StandingCounts(list) => self.standing_list() == *list,
            _ => true,
        });
        if !same {
            return PresetOpened::Overtaken;
        }
        let mut opener = Opener {
            gate: self,
            yes,
            hook_entry: asked.hook_entry,
            look: self.look_at_machine(),
            clicked: clicked.seen.elsewhere,
            left: asked.question.opens().len(),
            levels: Vec::new(),
            also: Vec::new(),
        };
        match open(asked.question, &mut opener) {
            Opened::All => PresetOpened::All,
            Opened::Overtaken => PresetOpened::Overtaken,
            Opened::Failed { at, left_open } => PresetOpened::Failed { at, left_open },
        }
    }

    /// Whether a switch of the developer mode is off now, and at the next
    /// start: neither the entry that is stored nor a seal that still stands
    /// may say otherwise.
    fn developer_taken(&self, what: Narrowing) -> Taken {
        if !is_taken(self.developer_switches(), what) {
            return Taken::Not;
        }
        let Some(store) = self.store() else {
            return Taken::Kept;
        };
        match stored_developer(&store) {
            Some((_, mode)) if mode.on && !is_taken(mode, what) => Taken::ThisRunOnly,
            _ if self.seal_gives_developer(&store, what) => Taken::ThisRunOnly,
            _ => Taken::Kept,
        }
    }

    /// Whether the open vault still has a seal over a developer mode that is on
    /// after the next start without this taken: the vault did not take the
    /// write, and the old file, put back, would count again (finding L6 of the
    /// review of 28 December 2026).
    fn seal_gives_developer(&self, store: &Store, what: Narrowing) -> bool {
        let Reading::Open(opened) = self.seals().reading() else {
            return false;
        };
        opened.sealed_ids(DEVELOPER_KIND).iter().any(|id| {
            let fits = |entry: &serde_json::Value| opened.holds(DEVELOPER_KIND, id, entry);
            if live_value(store, DEVELOPER_KIND, id).is_some_and(|entry| fits(&entry)) {
                return false;
            }
            // Which one it was made over, by trying all there are. One that is
            // none of them is not known to be harmless.
            let sealed = every_developer_mode()
                .find(|mode| serde_json::to_value(mode).is_ok_and(|entry| fits(&entry)));
            sealed.is_none_or(|mode| mode.on && !mode.off_at_start && !is_taken(mode, what))
        })
    }

    /// Writes the developer mode and has it hold, with the turn at the disk:
    /// for [`Opener`] alone, which has the user's yes to it. In this run it is
    /// on only once it has its seal.
    fn put_developer_in_turn(&self, yes: Yes<'_>, mode: DeveloperMode) -> bool {
        if self.yes_waits_for_vault() {
            return false;
        }
        let Some(store) = self.store() else {
            return self.no_yes(VoidReason::NoPlace);
        };
        let known = stored_developer(&store).map(|(id, _)| id);
        let Some(id) = known.or_else(|| self.stored(Store::new_id())) else {
            return false;
        };
        let counts = self.put_yes(yes, &store, DEVELOPER_KIND, &id, &mode);
        if counts {
            self.state().developer = mode;
        }
        counts
    }

    /// Writes into the log, once, that what a preset had opened until the next
    /// start ended with the run before. For the thread that may wait, at the
    /// start of the run that keeps the window: one beside another Mimir ends
    /// nothing.
    pub fn log_ended_preset(&self) {
        let Some(store) = self.store() else {
            return;
        };
        let was_on = stored_developer(&store).is_some_and(|(_, mode)| mode.on && mode.off_at_start);
        if !was_on || self.developer_switches().on {
            return;
        }
        let Some((id, chosen)) = unsaid_end(&store) else {
            return;
        };
        if self.note_preset_of(PRESET_ENDED, &chosen) {
            let _ = store.put(ACTIVE_KIND, &id, &ActiveValue::ended(&chosen));
        }
    }
}

/// The switches for the stricter part, on the thread that may wait.
struct Narrower<'a> {
    gate: &'a Gate,
    core: &'a dyn CoreSide,
    hook_entry: HookEntry,
    /// What the click took: not done again. What the user gave since, in this
    /// window, is their later word.
    at_click: Vec<(Narrowing, Taken)>,
    /// What the core said it keeps. The store says the same once the vault is
    /// open to seal it.
    record_on: bool,
    vault_lock: Option<VaultAutoLock>,
}

impl Switches for Narrower<'_> {
    fn posture(&self) -> Posture {
        let mut now = self.gate.posture(self.hook_entry);
        if self.record_on && now.record == RecordLevel::Off {
            now.record = RecordLevel::Actions;
        }
        if self.vault_lock.is_some() && now.vault_lock.is_some() {
            now.vault_lock = self.vault_lock;
        }
        now
    }

    fn take(&mut self, what: Narrowing) -> Taken {
        if let Some((_, how)) = self.at_click.iter().find(|(known, _)| *known == what) {
            return *how;
        }
        let gate = self.gate;
        match what {
            Narrowing::LevelOff(level) => {
                taken_of(gate.take_on_machine(&[MachineItem::Level(level)]))
            }
            Narrowing::StandingHeld => taken_of(gate.take_on_machine(&[MachineItem::Standing])),
            Narrowing::HookAsks => taken_of(gate.local_hook_asks()),
            Narrowing::DeveloperOff
            | Narrowing::DeveloperSshOff
            | Narrowing::DeveloperEndsAtStart => {
                if let Some(mode) = without(gate.developer_switches(), what) {
                    gate.finish(gate.begin(UserChange::Developer(mode)));
                }
                gate.developer_taken(what)
            }
            Narrowing::RecordOn => {
                self.record_on = self.core.record_on();
                match (self.record_on, gate.rights_wait_for_vault()) {
                    (false, _) => Taken::Not,
                    // Without its seal a stored choice switches nothing on.
                    (true, true) => Taken::ThisRunOnly,
                    (true, false) => Taken::Kept,
                }
            }
            // A shorter time holds without its seal as well.
            Narrowing::VaultLocksWithin(time) => {
                if self.core.vault_locks_within(time) {
                    self.vault_lock = Some(time);
                    Taken::Kept
                } else {
                    Taken::Not
                }
            }
        }
    }

    /// The stricter part opens nothing.
    fn give(&mut self, _what: Opening) -> bool {
        false
    }
}

/// The switches for what the user said yes to. Lives inside one turn at the
/// disk, so it takes none itself.
struct Opener<'a> {
    gate: &'a Gate,
    yes: Yes<'a>,
    hook_entry: HookEntry,
    /// The register as it was when nothing had been given yet.
    look: Look,
    clicked: Moment,
    /// How many openings are still to come.
    left: usize,
    /// What the last one gives in one write: the levels, and the approvals.
    levels: Vec<MachineItem>,
    also: Vec<MachineItem>,
}

impl Switches for Opener<'_> {
    fn posture(&self) -> Posture {
        self.gate.posture(self.hook_entry)
    }

    /// Takes back what was opened in this very turn.
    fn take(&mut self, what: Narrowing) -> Taken {
        let gate = self.gate;
        match what {
            Narrowing::LevelOff(level) => {
                taken_of(gate.take_on_machine_in_turn(&[MachineItem::Level(level)]))
            }
            Narrowing::StandingHeld => {
                taken_of(gate.take_on_machine_in_turn(&[MachineItem::Standing]))
            }
            Narrowing::DeveloperOff
            | Narrowing::DeveloperSshOff
            | Narrowing::DeveloperEndsAtStart => {
                let Some(mode) = without(gate.developer_switches(), what) else {
                    return Taken::Not;
                };
                let untold = {
                    let mut state = gate.state();
                    state.developer = state.developer.at_most(mode);
                    state.took_away()
                };
                gate.tell(untold);
                let _ = gate.take_at_click(&UserChange::Developer(mode));
                gate.developer_taken(what)
            }
            // Nothing that opens is undone by one of these.
            Narrowing::HookAsks | Narrowing::RecordOn | Narrowing::VaultLocksWithin(_) => {
                Taken::Not
            }
        }
    }

    fn give(&mut self, what: Opening) -> bool {
        self.left = self.left.saturating_sub(1);
        let now = self.gate.developer_switches();
        let developer = |mode| self.gate.put_developer_in_turn(self.yes, mode);
        let done = match what {
            Opening::StandingCounts => {
                self.also.push(MachineItem::Standing);
                true
            }
            Opening::LevelOn(level) => {
                self.levels.push(MachineItem::Level(level));
                true
            }
            Opening::DeveloperOn => developer(DeveloperMode {
                on: true,
                off_at_start: true,
                ..now
            }),
            Opening::DeveloperSshOn => developer(DeveloperMode {
                ssh: true,
                off_at_start: true,
                ..now
            }),
        };
        // The last one: now the register, in one write, and the run.
        done && (self.left > 0
            || self.gate.levels_on_in_turn(
                &self.levels,
                &self.also,
                &self.look,
                self.clicked,
                Some(self.yes),
            ))
    }
}
