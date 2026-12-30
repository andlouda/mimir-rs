//! What the window says for as long as it runs because the data directory
//! does not open (`mimir_core::data_place`, `docs/SPEC.md`, "Ein
//! Datenverzeichnis, das sich nicht öffnen lässt"), and which panes begin
//! isolated because nothing kept says otherwise.
//!
//! The notice is no notice like the others: it has a bar of its own, before
//! every other notice, and no other notice hides it (finding SO-16 of the
//! review of 25 December 2026: it stood last in line, and any failure,
//! notice or note did). Only the user closes it, since 30 December 2026
//! (`super::said`), and that changes nothing below: what it says holds until
//! the directory is mended and Mimir is started again.
//!
//! While the directory does not open every pane begins isolated: which pane the user had
//! isolated is kept in that directory and cannot be read. **Only a pane
//! this run made can be let go by the user** (finding SO-2 of the review
//! of 25 December 2026): a session that was there before the run may be
//! the very one whose isolation was sealed, and the aim of whoever damaged
//! the directory. For those the toggle answers with what mends it. The
//! gate holds the same rule by itself
//! (`mimir_core::access`, `place`).
//!
//! In every run, a session of this machine from before the run that the
//! kept list does not name begins isolated (finding SO-1): a session made
//! while the directory could not be used has no entry, so after the mend
//! nothing said that its pane had been isolated, and it came up as an
//! ordinary pane with all it had shown. "An entry that is gone releases
//! nothing" holds for an entry that was never written as well.

use std::collections::BTreeSet;

use gpui::Context;
use mimir_proto::PaneId;
use rust_i18n::t;

use super::{MessageKind, Workspace};

impl Workspace {
    /// The data directory does not open: `notice` says where it is, why,
    /// and what mends it. Called once, before the first pane is known.
    pub fn stand_on_unusable_data(&mut self, notice: String, cx: &mut Context<Self>) {
        self.data_unusable = Some(notice);
        self.say_again(MessageKind::DataUnusable);
        cx.notify();
    }

    /// What there is to say for the whole run if the directory does not
    /// open, also once the user closed the bar with it (`super::said`).
    pub fn unusable_data_notice(&self) -> Option<&str> {
        self.data_unusable.as_deref()
    }

    /// The sessions of this machine that what the last run kept names: its
    /// list of sessions, whatever it says of each. Called by a run that
    /// keeps such a list, before the first pane is known. A session from
    /// before this run that is not among them begins isolated.
    pub fn sessions_named_by_the_list(&mut self, named: BTreeSet<String>) {
        self.named_sessions = Some(named);
    }

    /// Whether this session is one from before this run that the kept list
    /// does not name. Never where no list is kept, and never for a session
    /// this run made.
    pub(super) fn is_unnamed_from_before(&self, name: &str) -> bool {
        !self.made_here.contains(name)
            && self
                .named_sessions
                .as_ref()
                .is_some_and(|named| !named.contains(name))
    }

    /// Whether this run made the pane: it shows a session of this machine
    /// that this run made.
    fn is_made_here(&self, pane: PaneId) -> bool {
        !self.pane_hosts.contains_key(&pane)
            && self
                .sessions
                .get(&pane)
                .is_some_and(|name| self.made_here.contains(name))
    }

    /// Whether the isolation of this pane is not ended at the user's wish,
    /// and says why: the data directory does not open and the pane is none
    /// this run made.
    pub(super) fn refuses_to_let_go(&mut self, pane: PaneId, cx: &mut Context<Self>) -> bool {
        if self.data_unusable.is_none() || self.is_made_here(pane) {
            return false;
        }
        self.notice = Some(t!("notice.data_unusable_no_lift", pane = pane.0).into_owned());
        cx.notify();
        true
    }
}
