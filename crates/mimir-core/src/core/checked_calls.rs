//! The calls of checked tools that the agent of a pane has open, and what is
//! known of each: may Claude Code ask its user because of Mimir's hook there?
//! (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas"; finding M2 of the
//! review of `43d38de9..c481c9e0`).
//!
//! Claude Code waits for every hook of `PreToolUse`, then shows its dialog,
//! and tells of it while the dialog stands already. From the beginning of a
//! call until something shows that no question of Mimir's hook stands for it,
//! the core cannot know. This is the one book of calls the rule goes by; the
//! one beside it ([`crate::hooks::calls`]) is for what the window shows, and a
//! prompt empties it. What ends a call here:
//!
//! - the end of that very call, by its id, of the subagent that made it, or of
//!   the process that made it: a dialog goes with its program;
//! - on this machine the last words of the hooks: **as many as checking entries
//!   stand in the settings of that Claude Code**, each saying that it asks
//!   nothing about this call ([`CheckedCalls::settled`]). One that never spoke
//!   may have had the shell around it ask: its program is gone, it was ended, or
//!   it did not reach the core (findings M1 and L1 of the review of
//!   `0f95595d..bd596304`). Where nobody can say how many stand there, no word
//!   counts. The scripts on a host say no such word.
//!   **Unless any hook asked about it**: two may check the same call
//!   and not agree (two Mimirs, two versions, one too slow), and Claude Code
//!   takes the stricter word. In whichever order the two come, "asked" wins
//!   ([`CheckedCalls::asked`]; finding M1 of the review of
//!   `9d07e04f..0f95595d`). Where a question came that names no call, every
//!   call may be the one, and no such word counts;
//! - the agent at rest, after a prompt of the user's that is younger than the
//!   call ([`super::question_doubt`]).
//!
//! Never the time that passed, nor the end of a call that is not named, nor a
//! prompt: the line goes in beside a dialog that stands on (seen with 2.1.358
//! on 1 January 2027, the agent's own dialog as well as that of a subagent).
//! What cannot be told apart stays open: Mimir then asks once more.

use std::time::Instant;

use crate::lineage::ProcessId;

/// The rules by which a hook asks that could not tell of its call: too large for
/// a line, or not to be read. A text somebody showed of that call is not its.
const COULD_NOT_TELL: [&str; 5] = [
    "too_long",
    "unreadable",
    "check_failed",
    "checker_failed",
    "newer",
];

/// The most calls that are kept of a pane.
const MOST: usize = 64;

/// Who said something of a call, as far as the processes show it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Speaker {
    /// The Claude Code whose hook it was; `None` where nobody can say.
    pub(crate) agent: Option<ProcessId>,
    /// How many checking entries of Mimir's stand in the settings that one
    /// takes its hooks from ([`super::checking_entries`]); `None` where nobody
    /// can say.
    pub(crate) entries: Option<u32>,
}

/// Which call a line of a hook is about, and who said it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct About {
    /// What Claude Code calls the call; `None` from a hook of before.
    pub(crate) call: Option<String>,
    pub(crate) by: Speaker,
}

/// Whose call it is, by the processes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Maker {
    /// Nobody has said anything of it yet.
    Unheard,
    One(ProcessId),
    /// Two said different things, or one cannot be told.
    Unknown,
}

/// What a hook showed of a call that it asks about in the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shown {
    /// The text and everything beside it, as one number.
    print: u64,
    /// The rule the hook asks by.
    rule: &'static str,
}

#[derive(Debug)]
struct Call {
    /// `None` where the line named none: nothing can name its end.
    id: Option<String>,
    /// The subagent that made it; `None` for the agent itself.
    agent: Option<String>,
    /// The Claude Code that made it.
    maker: Maker,
    /// Its beginning was told, and with it who made it. Not yet, where the
    /// word of a hook was quicker.
    begun: bool,
    /// Mimir's hook was known to check, or may have, when it began: what the
    /// settings say later takes no dialog away that stands.
    checked: bool,
    /// How often the core judged it for a hook that named it.
    judged: u32,
    /// How many hooks said as their last word that they ask nothing about it.
    settled: u32,
    /// How many such words it takes: the most entries that were seen to stand.
    needed: u32,
    /// Nobody could say how many it takes.
    uncounted: bool,
    /// A hook of Mimir's asks the user about it, or may be the one that does.
    /// Nothing takes that back but the end of the call.
    asked: bool,
    /// Its hook has the question put in the window of Mimir and asks nothing
    /// in the terminal.
    held: bool,
    /// A dialog that may be about it was told.
    told: bool,
    /// Since when a dialog of its agent is known, any of which may be its.
    dialog: Option<Instant>,
    /// What the first word of a hook showed of it ([`CheckedCalls::shown`]).
    shown: Option<Shown>,
    /// A hook said that it asks about it, in a line without its text.
    worded: bool,
    /// What was said of it does not fit together: nobody's answer to what the
    /// window showed is one to what stands in the terminal.
    distrusted: bool,
    /// When the core heard of it.
    since: Instant,
}

impl Call {
    fn of(id: Option<&str>) -> Self {
        Self {
            id: id.map(str::to_owned),
            agent: None,
            maker: Maker::Unheard,
            begun: false,
            checked: true,
            judged: 0,
            settled: 0,
            needed: 1,
            uncounted: false,
            asked: false,
            held: false,
            told: false,
            dialog: None,
            shown: None,
            worded: false,
            distrusted: false,
            since: Instant::now(),
        }
    }

    /// Whether its end, told now, fits what is known: a question of Mimir's
    /// hook ends by a key, and so does any dialog. `key`: when the pane last
    /// took one. Whoever can write to the socket of the hooks can say that a
    /// call ended whose dialog stands.
    fn may_have_ended(&self, key: Option<Instant>) -> bool {
        match self.dialog {
            Some(since) => key.is_some_and(|key| key >= since),
            None => !self.asked && self.shown.is_none(),
        }
    }

    /// Whether nothing says yet that no question of the hook comes of it.
    fn is_open(&self) -> bool {
        self.asked || self.uncounted || self.settled < self.needed.max(self.judged)
    }

    /// Whether anything but "I ask nothing" is known of it.
    fn is_there(&self) -> bool {
        self.begun || self.asked
    }

    /// Whether this agent may have made it.
    fn may_be_of(&self, agent: Option<&str>) -> bool {
        !self.begun || self.agent.as_deref() == agent
    }

    fn is_heard_of(&mut self, agent: Option<ProcessId>) {
        self.maker = match (self.maker, agent) {
            (Maker::Unheard, Some(agent)) => Maker::One(agent),
            (Maker::One(known), Some(agent)) if known == agent => Maker::One(known),
            _ => Maker::Unknown,
        };
    }

    /// Takes a word of a hook. Whether its judgement was one that named the
    /// call, or there was none: then nothing is known of a judgement without a
    /// name.
    fn word_came(&mut self, by: Speaker) {
        self.is_heard_of(by.agent);
        match by.entries {
            Some(entries) => self.needed = self.needed.max(entries),
            None => self.uncounted = true,
        }
    }
}

/// See the module.
#[derive(Debug, Default)]
pub(super) struct CheckedCalls {
    calls: Vec<Call>,
    /// More began than are kept, last at this moment; and whether Mimir's hook
    /// was known to check then, or may have.
    more: Option<(Instant, bool)>,
    /// Questions of the hook that named no call.
    unnamed: Unnamed,
    /// Since when nothing that is known of this pane says which dialog is in
    /// front: until the agent was at rest.
    no_key: Option<Instant>,
}

/// What hooks of before did, whose check names no call: questions of Mimir's
/// hook of which nobody said which call they are about.
#[derive(Debug, Default)]
struct Unnamed {
    /// The core judged "ask", and the last word of that hook, which names the
    /// call, has not come yet.
    judged: u32,
    /// The same where it judged anything else. The hook may have been ended
    /// before that word, and then the shell around it has Claude Code ask. Over
    /// with the calls: none ends before every hook of it is done.
    awaited: u32,
    /// A hook said "asked" and no call: one of before, or one that could not
    /// read its input.
    said: u32,
    /// When the last of them came.
    since: Option<Instant>,
}

impl Unnamed {
    fn any(&self) -> bool {
        self.asks() || self.awaited > 0
    }

    /// Whether one of them is a question for sure.
    fn asks(&self) -> bool {
        self.judged > 0 || self.said > 0
    }

    /// A last word came whose judgement named no call. Whose judgement it was
    /// is not said; how many are still to come is known all the same.
    fn word_came(&mut self, asks: bool) {
        if asks && self.judged > 0 {
            self.judged -= 1;
        } else {
            self.awaited = self.awaited.saturating_sub(1);
        }
    }
}

impl CheckedCalls {
    /// A call of a checked tool began. `checked`: Mimir's hook checks there,
    /// as far as anybody knows; `maker`: the Claude Code that told it.
    pub(super) fn began(
        &mut self,
        id: Option<&str>,
        agent: Option<&str>,
        checked: bool,
        maker: Option<ProcessId>,
    ) {
        let Some(call) = self.entry(id, checked) else {
            return;
        };
        if !call.begun {
            call.begun = true;
            call.agent = agent.map(str::to_owned);
            call.checked = checked || call.asked || call.judged > 0;
        }
        call.checked |= checked;
        call.is_heard_of(maker);
    }

    /// The call of this id, kept from here on. `None` where there is no room.
    fn entry(&mut self, id: Option<&str>, checked: bool) -> Option<&mut Call> {
        let known = id.and_then(|id| {
            self.calls
                .iter()
                .position(|call| call.id.as_deref() == Some(id))
        });
        let at = match known {
            Some(at) => at,
            None => {
                if self.calls.len() >= MOST {
                    // One of which every hook said that it asks nothing makes
                    // room: what is heard of it later begins anew, and open.
                    let is_unnamed = self.unnamed.any();
                    let idle = self
                        .calls
                        .iter()
                        .position(|call| !is_unnamed && !call.is_open());
                    match idle {
                        Some(idle) => drop(self.calls.remove(idle)),
                        None => {
                            self.is_full(checked);
                            return None;
                        }
                    }
                }
                self.calls.push(Call::of(id));
                self.calls.len() - 1
            }
        };
        self.calls.get_mut(at)
    }

    fn is_full(&mut self, checked: bool) {
        let was_checked = self.more.is_some_and(|(_, was_checked)| was_checked);
        self.more = Some((Instant::now(), checked || was_checked));
    }

    /// The core judged a call for a hook; `asks`: that the user is to be
    /// asked. The last word of that hook, which names the call, comes behind
    /// it, or never. `id`: `None` from a hook of before.
    pub(super) fn judged(&mut self, asks: bool, id: Option<&str>, by: Speaker) {
        if id.is_some() {
            if let Some(call) = self.entry(id, true) {
                call.judged = call.judged.saturating_add(1);
                call.word_came(by);
            }
            return;
        }
        let count = match asks {
            true => &mut self.unnamed.judged,
            false => &mut self.unnamed.awaited,
        };
        *count = count.saturating_add(1);
        self.unnamed.since = Some(Instant::now());
    }

    /// A hook said its last word on this call, and it is a question: from here
    /// on no word of another hook settles that call. `None`: it did not say
    /// which call.
    pub(super) fn asked(&mut self, id: Option<&str>, by: Speaker) {
        if id.is_none() {
            self.unnamed.word_came(true);
            self.unnamed.said = self.unnamed.said.saturating_add(1);
            self.unnamed.since = Some(Instant::now());
            return;
        }
        let mut was_named = false;
        if let Some(call) = self.entry(id, true) {
            call.word_came(by);
            call.asked = true;
            call.worded = true;
            was_named = call.judged > 0;
        }
        if !was_named {
            self.unnamed.word_came(true);
        }
    }

    /// Whether a question came that named no call.
    pub(super) fn has_unnamed(&self) -> bool {
        self.unnamed.asks()
    }

    /// The question that was known is over, by evidence: so are those that
    /// named no call.
    pub(super) fn question_is_over(&mut self) {
        self.unnamed = Unnamed::default();
    }

    /// A hook of this machine said its last word on this call, and it is no
    /// question of that hook. What another one asked stands
    /// ([`CheckedCalls::asked`]), and so does what another one did not say yet.
    pub(super) fn settled(&mut self, id: &str, by: Speaker) {
        let mut was_named = false;
        if let Some(call) = self.entry(Some(id), true) {
            call.word_came(by);
            call.settled = call.settled.saturating_add(1);
            was_named = call.judged >= call.settled;
        }
        if !was_named {
            self.unnamed.word_came(false);
        }
    }

    /// The hook of this call has the question put in the window of Mimir: it
    /// asks nothing in the terminal, whatever comes of it, and the shell around
    /// it denies where it fails.
    pub(super) fn held(&mut self, id: &str) {
        if let Some(call) = self.entry(Some(id), true) {
            call.held = true;
        }
    }

    /// Whether this call was held, and every hook has said since that it asks
    /// nothing, of every call there is: no question of theirs stands in the
    /// terminal.
    pub(super) fn was_held_and_all_are_settled(&self, id: &str) -> bool {
        let named = |call: &&Call| call.id.as_deref() == Some(id);
        self.calls.iter().find(named).is_some_and(|call| call.held)
            && self.more.is_none()
            && !self.unnamed.any()
            && !self.calls.iter().any(Call::is_open)
    }

    /// A hook tells of this call, which it asks about in the terminal, with
    /// its text. Whether that fits everything that was said of it: the first
    /// such word, or the same once more, and no word without a text before it.
    /// Whoever can write to the socket of the hooks can tell of a call with a
    /// text of its choice; the hook of the call tells of it too, and the two
    /// then differ.
    pub(super) fn shown(&mut self, id: &str, print: u64, rule: &'static str) -> bool {
        let shown = Shown { print, rule };
        let Some(call) = self.entry(Some(id), true) else {
            return false;
        };
        let fits = match call.shown {
            Some(first) => first == shown,
            None => !call.worded,
        };
        call.shown.get_or_insert(shown);
        call.distrusted |= !fits;
        !call.distrusted
    }

    /// The last word of a hook on this call is that it asks by this rule.
    /// Whether that fits what was shown of the call.
    pub(super) fn word_fits(&mut self, id: &str, rule: &str) -> bool {
        let Some(call) = self.named(id) else {
            return false;
        };
        let fits =
            !COULD_NOT_TELL.contains(&rule) && call.shown.is_none_or(|shown| shown.rule == rule);
        call.distrusted |= !fits;
        fits
    }

    fn named(&mut self, id: &str) -> Option<&mut Call> {
        self.calls
            .iter_mut()
            .find(|call| call.id.as_deref() == Some(id))
    }

    /// What was said of this call was not read, or does not fit.
    pub(super) fn distrust(&mut self, id: &str) {
        if let Some(call) = self.entry(Some(id), true) {
            call.distrusted = true;
        }
    }

    /// Whether anything is kept that only the rest of the agent ends.
    pub(super) fn wait_for_rest(&self) -> bool {
        self.no_key.is_some() || self.more.is_some() || self.unnamed.any() || !self.calls.is_empty()
    }

    /// From here on nothing says which dialog is in front.
    pub(super) fn no_key_until_rest(&mut self) {
        self.no_key = Some(Instant::now());
    }

    /// The one call a question of the hook may stand for in the terminal, where
    /// everything that was said of it fits; and whether that holds for no call
    /// at all. `Err`: nobody can say.
    pub(super) fn the_one_question(&self) -> Result<Option<&str>, ()> {
        if self.no_key.is_some() || self.unnamed.any() {
            return Err(());
        }
        let ids = self.unsettled_ids().ok_or(())?;
        match ids[..] {
            [] => Ok(None),
            [id] => {
                let call = self
                    .calls
                    .iter()
                    .find(|call| call.id.as_deref() == Some(id));
                let fits = call.is_some_and(|call| call.shown.is_some() && !call.distrusted);
                fits.then_some(Some(id)).ok_or(())
            }
            _ => Err(()),
        }
    }

    /// Looks at the end of calls that is told now, before they are taken out:
    /// where one cannot have ended yet, somebody else said so. `key`: when the
    /// pane last took a key.
    pub(super) fn end_is_told(
        &mut self,
        id: Option<&str>,
        agent: Option<&str>,
        key: Option<Instant>,
    ) {
        let is_it = |call: &Call| match (id, agent) {
            (Some(id), _) => call.id.as_deref() == Some(id),
            (None, Some(agent)) => call.begun && call.agent.as_deref() == Some(agent),
            (None, None) => false,
        };
        let fits = |call: &Call| call.may_have_ended(key);
        if self.calls.iter().any(|call| is_it(call) && !fits(call)) {
            self.no_key_until_rest();
        }
    }

    /// A dialog of this agent was told by the agent itself.
    pub(super) fn dialog_stands(&mut self, agent: Option<&str>) {
        for call in self.calls.iter_mut().filter(|call| call.may_be_of(agent)) {
            call.dialog.get_or_insert_with(Instant::now);
        }
    }

    /// A call ended. One that is not named ends none that is kept.
    pub(super) fn ended(&mut self, id: Option<&str>) {
        if id.is_some() {
            self.calls.retain(|call| call.id.as_deref() != id);
            self.none_is_awaited_without_a_call();
        }
    }

    /// A subagent ended, and with it its calls.
    pub(super) fn agent_ended(&mut self, agent: Option<&str>) {
        if agent.is_some() {
            self.calls
                .retain(|call| !call.begun || call.agent.as_deref() != agent);
            self.none_is_awaited_without_a_call();
        }
    }

    /// The calls of a Claude Code that is gone are over, and their dialogs with
    /// it (finding L5 of the review of `0f95595d..bd596304`: one that the agent
    /// started by its own shell, whose events are not the pane's). Only where
    /// all that was said of a call came from that one process.
    pub(super) fn makers_are_gone(&mut self, runs: impl Fn(ProcessId) -> bool) {
        let before = self.calls.len();
        self.calls.retain(|call| match call.maker {
            Maker::One(process) => runs(process),
            Maker::Unheard | Maker::Unknown => true,
        });
        if self.calls.len() < before {
            self.none_is_awaited_without_a_call();
        }
    }

    fn none_is_awaited_without_a_call(&mut self) {
        if !self.calls.iter().any(Call::is_there) {
            self.unnamed.awaited = 0;
        }
    }

    /// Whether a dialog the core hears of now can only be the agent's own:
    /// the hook said of every open call it may be about that it asks nothing,
    /// and one of them had no dialog yet, which this one is. `whose`: the
    /// agent that asks (`None`: a notice, which does not say).
    pub(super) fn dialog_is_the_agents_own(&mut self, whose: Option<Option<&str>>) -> bool {
        let may_be = |call: &Call| whose.is_none_or(|agent| call.may_be_of(agent));
        let is_open = self.calls.iter().any(|call| may_be(call) && call.is_open());
        if self.more.is_some() || self.unnamed.any() || is_open {
            return false;
        }
        let fresh = self
            .calls
            .iter_mut()
            .find(|call| call.begun && may_be(call) && !call.told);
        match fresh {
            Some(call) => {
                call.told = true;
                true
            }
            None => false,
        }
    }

    /// A dialog of this agent was told, and it is not the agent's own. A call
    /// has to be open for it, whatever a hook said of it: one that is settled
    /// is none. Where the agent has only such, each of them may be the one;
    /// where it has none at all, the beginning never came, and no end can name
    /// it.
    pub(super) fn dialog_told(&mut self, agent: Option<&str>) {
        let is_unnamed = self.unnamed.any();
        let (mut has_any, mut has_open) = (false, false);
        let there = |call: &Call| call.is_there() && call.may_be_of(agent);
        for call in self.calls.iter().filter(|call| there(call)) {
            has_any = true;
            has_open |= call.is_open();
        }
        if !has_any {
            self.began(None, agent, true, None);
        } else if is_unnamed || !has_open {
            let its = self.calls.iter_mut().filter(|call| there(call));
            its.for_each(|call| call.asked = true);
        }
    }

    /// Nothing of the agent runs that could ask: what began before this
    /// moment is over, whether or not its end was told.
    pub(super) fn at_rest(&mut self, before: Instant) {
        self.calls.retain(|call| call.since >= before);
        self.more = self.more.filter(|(since, _)| *since >= before);
        self.no_key = self.no_key.filter(|since| *since >= before);
        if self.unnamed.since.is_some_and(|since| since < before) {
            self.unnamed = Unnamed::default();
        }
    }

    /// The ids of the calls a question of the hook may stand for or come
    /// ([`CheckedCalls::may_ask`]), for the key the core presses itself
    /// (`super::terminal_key`). `None` where they cannot all be named: one of
    /// them has no id, or more began than are kept. A call a hook asked about
    /// is one whatever another hook said of it, and where a question came that
    /// names no call every call may be the one.
    pub(super) fn unsettled_ids(&self) -> Option<Vec<&str>> {
        if self.more.is_some() {
            return None;
        }
        let is_unnamed = self.unnamed.any();
        let may = |call: &&Call| call.is_open() || (is_unnamed && call.is_there());
        let open = self.calls.iter().filter(may);
        open.map(|call| call.id.as_deref()).collect()
    }

    /// Whether a question of the hook may stand for one of them, or come.
    /// `checks`: Mimir's hook checks there now, or may. A call that began while
    /// it did, or that was asked about, counts without that.
    pub(super) fn may_ask(&self, checks: bool) -> bool {
        let is_unnamed = self.unnamed.any();
        let may = |call: &Call| {
            (call.is_open() || (is_unnamed && call.is_there()))
                && (checks || call.checked || call.asked)
        };
        let more = self.more.is_some_and(|(_, checked)| checks || checked);
        more || self.calls.iter().any(may)
    }
}

#[cfg(test)]
#[path = "checked_calls_tests.rs"]
mod tests;
