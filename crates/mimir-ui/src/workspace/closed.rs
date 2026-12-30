//! What the window closes to clients beside the core, and what it hands
//! the gate of a pane (`docs/SPEC.md`, "Isolation: was über ein Terminal
//! hinaus gilt", findings I1, I6, I7 and I8 of the audit of the isolation).
//!
//! - The window has its own copy of the terminal of every pane, and
//!   answers a client's "last output" from it. The core says where it
//!   closed its own, right behind the output before that place
//!   (`Event::PaneClosedToClients`, a word of the core's, never bytes of
//!   the output), and the window closes its copy when it takes the word
//!   ([`Workspace::closed_to_clients`]). Between the user's lifting and
//!   that word, and for the pieces the core closes behind it, the window
//!   closes each piece in the turn it feeds it
//!   ([`Workspace::closes_fed_piece`]): the gate may hear "open" in
//!   between, and no client is to read a piece of the isolated time out
//!   of the window's copy in that moment.
//! - **How an isolation came** is the window's to say
//!   ([`Workspace::isolation_began`]): the core writes down which pane
//!   runs isolated, and one that is isolated only until the window knows
//!   whose pane it is, is none to write down.
//! - **The title** a program set is content of the pane. One of the time a
//!   pane was isolated, or of before a pane entered a session that is
//!   closed, is not told to a client: it hears "Shell" until the program
//!   sets a title anew ([`Workspace::told_title`]). The user's own view is
//!   not changed.
//! - **An isolated pane** is handed to the gate with its number alone, so
//!   that the gate can count it: the second layer beside the gate's own
//!   ([`Workspace::kept_from_the_gate`]).

use mimir_core::CLOSED_TAIL;
use mimir_proto::control::PaneInfo;
use mimir_proto::{ClosedWhy, ErrorCode, IsolatedHow, PaneId, RecordIncomplete};
use rust_i18n::t;

use super::Workspace;

impl Workspace {
    /// The user lifted the isolation of a pane: the title it has now is of
    /// the isolated time. The core closes the terminal once, and once more
    /// after each of the next pieces of output ([`CLOSED_TAIL`]); until it
    /// has said all of these, a title that arrives is one of before.
    pub(super) fn hold_title(&mut self, pane: PaneId) {
        self.titles_held.insert(pane, 1 + CLOSED_TAIL);
        // And what arrives of the pane until the core has said where it
        // closed is of the isolated time: closed as it is fed.
        self.closes_as_fed.insert(pane, None);
    }

    /// Whether the piece of output that is fed now is closed to clients
    /// right behind it: the user lifted the isolation of the pane and the
    /// core has not said yet where it closed, or the piece is one of
    /// those the core closes behind that place ([`CLOSED_TAIL`]; the core
    /// counts the same pieces).
    pub(super) fn closes_fed_piece(&mut self, pane: PaneId) -> bool {
        match self.closes_as_fed.get_mut(&pane) {
            None => false,
            Some(None) => true,
            Some(Some(left)) => {
                *left = left.saturating_sub(1);
                if *left == 0 {
                    self.closes_as_fed.remove(&pane);
                }
                true
            }
        }
    }

    /// The core closed everything the pane holds at this place of its
    /// stream: the window's copy is closed at the same place, the title
    /// of before is held back, and a pane that begins closed says so to
    /// the user, with the reason.
    pub(super) fn closed_to_clients(
        &mut self,
        pane: PaneId,
        why: ClosedWhy,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(held) = self.panes.get(&pane) {
            held.view.update(cx, |view, _| view.close_to_clients());
        }
        // The core's word for the lifting: the pieces it closes behind it
        // are counted from here.
        if why == ClosedWhy::Lifted && self.closes_as_fed.contains_key(&pane) {
            self.closes_as_fed.insert(pane, Some(CLOSED_TAIL));
        }
        let awaited = self.titles_held.entry(pane).or_insert(0);
        *awaited = awaited.saturating_sub(1);
        let said = match why {
            // The sessions of before are said once for all of them
            // ([`Workspace::isolated_record_incomplete`]).
            ClosedWhy::Lifted | ClosedWhy::Tail | ClosedWhy::BeforeTheRecord => return,
            // Nobody reads on in a pane that is isolated right now.
            ClosedWhy::Entered if self.isolated.contains(&pane) => {
                t!("notice.pane_began_closed_isolated", pane = pane.0)
            }
            ClosedWhy::Entered => t!("notice.pane_began_closed", pane = pane.0),
            ClosedWhy::Unjudged => t!("notice.pane_began_closed_unjudged", pane = pane.0),
            ClosedWhy::SessionUnjudged => t!("notice.pane_began_closed_session", pane = pane.0),
        };
        self.note = Some(said.into_owned());
        cx.notify();
    }

    /// How the isolation of a pane came, for the core that writes down
    /// which pane runs isolated: only until the window knows whose pane it
    /// is, because of what its profile is for, carried over from the pane
    /// that showed its session before, because nothing proves that its session
    /// did not run so, or by the user. Where the core itself began the pane
    /// isolated, it knows better which of these it was, and its word goes
    /// before this one.
    pub fn isolation_began(&self, pane: PaneId) -> IsolatedHow {
        if self.unclaimed.contains(&pane) {
            IsolatedHow::Provisional
        } else if self.is_server_pane(pane) {
            IsolatedHow::Profile
        } else if self.was_isolated.contains(&pane) && self.data_unusable.is_some() {
            // With a data directory that does not open every pane begins so.
            IsolatedHow::PlaceUnusable
        } else if self.unproven.contains(&pane) {
            IsolatedHow::Unproven
        } else if self.was_isolated.contains(&pane) {
            IsolatedHow::Carried
        } else {
            IsolatedHow::User
        }
    }

    /// Entries of the panes that ran isolated do not read (`files` of
    /// them), or their place cannot be used (`files` is 0): the user is
    /// told what follows and where to look.
    pub(super) fn isolated_entries_unread(&mut self, files: u32, cx: &mut gpui::Context<Self>) {
        let said = match files {
            0 => t!("notice.isolated_entries_no_place"),
            files => t!("notice.isolated_entries_unread", files = files),
        };
        self.show_notice(said.into_owned(), cx);
    }

    /// The record of the panes that ran isolated does not say of every
    /// session that none ran in it: the user is told why and what follows, as
    /// a failure where entries were missing or changed, or a run ended
    /// without a word.
    pub(super) fn isolated_record_incomplete(
        &mut self,
        why: RecordIncomplete,
        cx: &mut gpui::Context<Self>,
    ) {
        let (said, is_failure) = match why {
            RecordIncomplete::BeforeTheRecord => (t!("notice.isolated_record_before"), false),
            RecordIncomplete::Unsealed => (t!("notice.isolated_record_unsealed"), false),
            RecordIncomplete::LostEarlier => (t!("notice.isolated_record_lost_earlier"), false),
            RecordIncomplete::Changed => (t!("notice.isolated_record_anew"), true),
            RecordIncomplete::EndedWithoutAWord => (t!("notice.isolated_record_unfinished"), true),
            RecordIncomplete::NotAllWritten => (t!("notice.isolated_record_unwritten"), true),
        };
        if is_failure {
            self.show_notice(said.into_owned(), cx);
        } else {
            self.note = Some(said.into_owned());
            cx.notify();
        }
    }

    /// A program that connected as an AI client was turned away before it
    /// was greeted: the user is told, with nothing of the program.
    pub(super) fn client_turned_away(&mut self, placed: bool, cx: &mut gpui::Context<Self>) {
        let said = if placed {
            t!("notice.client_in_isolated_pane")
        } else {
            t!("notice.client_not_placed")
        };
        self.show_notice(said.into_owned(), cx);
    }

    /// The program of a pane set its title. A client is told it again,
    /// unless the core has not yet said every place it closes: then the
    /// title can be one of the output that was on its way.
    pub(super) fn title_was_set(&mut self, pane: PaneId) {
        if self.titles_held.get(&pane) == Some(&0) {
            self.titles_held.remove(&pane);
        }
    }

    /// The title of a pane as a client is told it: what
    /// [`Workspace::pane_label`] says, or what a pane without a title is
    /// called while its title is held back.
    pub(super) fn told_title(&self, pane: PaneId) -> Option<String> {
        if !self.titles_held.contains_key(&pane) {
            return self.pane_label(pane);
        }
        self.panes.get(&pane)?;
        Some(self.described_with_isolation(pane, t!("pane.shell").into_owned()))
    }

    /// The core could not write the mark of a lifted isolation: the pane
    /// is isolated again, as it still is at the gate, and the user is told
    /// why (`crate::isolation_marks`, finding I4 of the audit of the
    /// isolation). A pane that is gone by now is none to isolate.
    pub fn isolation_not_lifted(
        &mut self,
        pane: PaneId,
        code: ErrorCode,
        message: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.panes.contains_key(&pane) {
            return;
        }
        self.isolate_by_user(pane, true, cx);
        let reason = crate::refusal::reason(code, message);
        let said = t!(
            "notice.isolation_not_lifted",
            pane = pane.0,
            reason = reason
        );
        self.show_notice(said.into_owned(), cx);
    }

    /// The core could not write down that a pane is isolated: the pane is
    /// isolated all the same, and the user is told that the mark holds for
    /// this run alone.
    pub fn isolation_not_written(
        &mut self,
        pane: PaneId,
        code: ErrorCode,
        message: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.panes.contains_key(&pane) {
            return;
        }
        let reason = crate::refusal::reason(code, message);
        let said = t!(
            "notice.isolation_not_written",
            pane = pane.0,
            reason = reason
        );
        self.show_notice(said.into_owned(), cx);
    }

    /// An isolated pane as the gate is handed it: its number, so that it
    /// can be counted, and nothing else.
    pub(super) fn kept_from_the_gate(pane: PaneId) -> PaneInfo {
        PaneInfo {
            pane: pane.0,
            title: String::new(),
            host: String::new(),
            active: false,
            minimized: false,
            zoomed: false,
            name: None,
            agent: None,
            tmux: false,
            folder: None,
            simple_commands_unasked: false,
        }
    }
}
