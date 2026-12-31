//! Open or closed: the word in the header of every pane that says whether AI
//! clients reach it, and is the control for it (docs/SPEC.md, "Zwei Arten von
//! Panes: offen und geschlossen", "Oberfläche").
//!
//! Closed is the user's isolation and nothing else. A click on "open" closes
//! the pane at once, as Ctrl+Shift+I does; a click on "closed" goes the way
//! that key goes to end an isolation, with the bar and the user's yes. Both
//! go through [`Workspace::isolate_by_user`]: nothing about an isolation is
//! decided here.
//!
//! A pane that is closed for another reason (a server, isolated in another
//! window, held back by a seal) says that reason in its own tag instead:
//! there is nothing to switch in this window.

use gpui::{prelude::*, AnyElement, App, Context, MouseButton, MouseDownEvent, Window};
use mimir_core::seal::SealState;
use mimir_proto::PaneId;

use super::Workspace;
use crate::tags::{self, Tag};

impl Workspace {
    /// Whether the pane is an open one: nothing keeps it from AI clients.
    /// Whether they come in at all, and what they are asked about, the
    /// switches say.
    pub fn is_open_pane(&self, pane: PaneId) -> bool {
        self.panes.contains_key(&pane)
            && !self.isolated.contains(&pane)
            && self.isolated_elsewhere_tag(pane).is_none()
            && !self.is_withheld(pane)
            && !self.is_server_pane(pane)
    }

    /// The tag that says a seal keeps this pane from AI clients, for its
    /// header and its row in the sidebar. It only says why, and decides
    /// nothing: whoever asks whether the pane is kept back asks
    /// [`Workspace::is_withheld`].
    ///
    /// None where the pane is marked as closed already, here or in another
    /// window: the entry of its session then says "isolated", which no open
    /// vault releases, so "vault shut" would stand on for the whole run.
    /// "Vault shut" only while it is, or while the window does not know.
    pub(super) fn withheld_mark(&self, pane: PaneId) -> Option<Tag> {
        let closed = self.isolated.contains(&pane) || self.isolated_elsewhere_tag(pane).is_some();
        if closed || !self.is_withheld(pane) {
            return None;
        }
        Some(match self.ai_state.seals {
            None | Some(SealState::Locked | SealState::Gone) => tags::withheld_tag(),
            Some(
                SealState::Open { .. }
                | SealState::Unreadable
                | SealState::NoVault
                | SealState::AfterVault,
            ) => tags::unchecked_tag(),
        })
    }

    /// The word of an open pane: strong while commands run there unasked,
    /// quiet else. `None` for a closed one.
    pub(super) fn open_word(&self, pane: PaneId) -> Option<Tag> {
        self.unasked_tag(pane)
            .or_else(|| self.is_open_pane(pane).then(tags::open_tag))
    }

    /// How wide the quiet word is, with the gap before it, at the default
    /// text size; 0 where the strong one or none stands. It takes its room
    /// from the name and the other tags, never from the buttons.
    pub(super) fn quiet_word_width(&self, pane: PaneId) -> f32 {
        if self.unasked_tag(pane).is_some() || !self.is_open_pane(pane) {
            return 0.;
        }
        tags::TAG_GAP + tags::tag_width(&tags::open_tag())
    }

    /// The word as it stands in the header: a chip that hears a click. The
    /// press is taken on its way down, before the header takes it for the
    /// beginning of a drag or a click on the name.
    pub(super) fn access_chip(&self, pane: PaneId, tag: &Tag, selector: String) -> AnyElement {
        let weak = self.weak.clone();
        tags::chip(tag, selector.clone())
            .id(selector)
            .cursor_pointer()
            .tooltip(tags::hover(tags::access_words(tag)))
            .capture_any_mouse_down(
                move |event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                    if event.button != MouseButton::Left {
                        return;
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    // The second click of a double click is no second wish: it
                    // would ask to open what the first one closed.
                    if event.click_count <= 1 {
                        let _ = weak.update(cx, |this, cx| this.access_pressed(pane, cx));
                    }
                },
            )
            .into_any_element()
    }

    /// The word in the header, or the entry of the menu, was used: the
    /// other way round from how the pane is now.
    pub(super) fn access_pressed(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        // As old as the last frame: the pane may be gone since.
        if self.panes.contains_key(&pane) {
            self.isolate_by_user(pane, !self.isolated.contains(&pane), cx);
        }
    }

    /// Tells the view of every pane whether the user closed it to AI, for
    /// the words of its context menu.
    pub(super) fn tell_closed(&self, cx: &mut Context<Self>) {
        for (pane, held) in &self.panes {
            let closed = self.isolated.contains(pane);
            held.view
                .update(cx, |view, cx| view.set_closed_to_ai(closed, cx));
        }
    }

    /// What the header of a pane says of AI clients, in words: "open",
    /// "closed" (or its sign where there is no room), or the reason it is
    /// closed for.
    pub fn header_access(&self, pane: PaneId) -> Option<String> {
        let open = self.open_word(pane);
        let closed = || {
            let says_so = |tag: &Tag| tags::is_steadfast(tag);
            // "Server" stands first; the user's own word says more.
            let mut said: Vec<Tag> = self.header_tags(pane).into_iter().filter(says_so).collect();
            said.sort_by_key(|tag| !tags::is_isolated(tag));
            said.into_iter().next()
        };
        open.or_else(closed).map(|tag| tag.text)
    }
}
