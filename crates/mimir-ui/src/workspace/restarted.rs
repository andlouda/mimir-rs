//! Panes of this machine after a restart of the machine (`docs/SPEC.md`,
//! "Lokale Panes nach einem Neustart des Rechners").
//!
//! Where the shell of each session of this machine works is asked of the
//! core in the round of the branches ([`Request::SessionDirectories`]) and
//! kept in the list of open sessions. When the machine was started anew,
//! the sessions are gone; the window then opens each anew under its old
//! name, in its old place and its old directory
//! ([`Request::ReopenPane`]), and the pane says that it is new: "started
//! anew" in its header and the sidebar, and a line between its header and
//! its terminal, until it is used. Nothing of it goes into the terminal,
//! so a client that reads the pane reads what the new shell wrote.
//!
//! [`Request::SessionDirectories`]: mimir_proto::Request::SessionDirectories
//! [`Request::ReopenPane`]: mimir_proto::Request::ReopenPane

use gpui::{div, prelude::*, relative, rgb, Context, Div, FontWeight, Stateful};
use mimir_proto::{PaneId, Response};
use rust_i18n::t;

use super::Workspace;
use crate::session_list::is_sound_directory;
use crate::startup::Persistence;
use crate::theme;

/// The most characters of a directory the line shows: of a longer one its
/// end after "…".
const SHOWN_DIRECTORY: usize = 160;

/// A directory as the line shows it: it came from the disk and is data.
/// Characters that are no text to be shown fall away; of a long one the
/// end is shown, which says most.
fn shown_path(directory: &str) -> String {
    let kept: Vec<char> = directory
        .chars()
        .filter(|character| !mimir_core::pane_name::is_refused(*character))
        .collect();
    if kept.len() <= SHOWN_DIRECTORY {
        return kept.into_iter().collect();
    }
    let mut shown = String::from("…");
    shown.extend(&kept[kept.len() - (SHOWN_DIRECTORY - 1)..]);
    shown
}

impl Workspace {
    /// Whether the core is to be asked where the shells of the sessions of
    /// this machine work: only while sessions are kept, and only if a pane
    /// of this machine shows one.
    pub(super) fn asks_for_directories(&self) -> bool {
        self.persistence == Persistence::Tmux
            && self
                .sessions
                .keys()
                .any(|pane| !self.pane_profiles.contains_key(pane))
    }

    /// Takes what the core said of where the shells work. Only a directory
    /// of a session that the pane it names shows right now counts, and only
    /// a sound one; a session the core did not tell keeps what was known.
    pub(super) fn directories_answered(&mut self, response: Response, cx: &mut Context<Self>) {
        let Response::SessionDirectories { directories } = response else {
            return;
        };
        let mut changed = false;
        for place in directories {
            let shows = self.sessions.get(&place.pane) == Some(&place.session)
                && !self.pane_profiles.contains_key(&place.pane);
            if !shows || !is_sound_directory(&place.directory) {
                continue;
            }
            if self.directories.get(&place.session) != Some(&place.directory) {
                self.directories.insert(place.session, place.directory);
                changed = true;
            }
        }
        // What is kept has changed: whoever keeps it looks again.
        if changed {
            cx.notify();
        }
    }

    /// Where the shell of a session of this machine works, as far as the
    /// window knows. For tests and the settings page.
    pub fn session_directory(&self, session: &str) -> Option<&str> {
        self.directories.get(session).map(String::as_str)
    }

    /// The lines a pane opened anew after a restart of the machine shows,
    /// in order; `None` for any other pane, and once the pane was used.
    pub fn restarted_words(&self, pane: PaneId) -> Option<Vec<String>> {
        if !self.restarted.contains(&pane) {
            return None;
        }
        let reopened = self.reopened.get(&pane)?;
        let mut lines = vec![
            t!("restarted.title").into_owned(),
            t!("restarted.what").into_owned(),
        ];
        match (&reopened.directory, reopened.at_home) {
            (Some(directory), false) => {
                lines.push(t!("restarted.in_directory").into_owned());
                lines.push(shown_path(directory));
            }
            (Some(directory), true) => {
                lines.push(t!("restarted.at_home").into_owned());
                lines.push(shown_path(directory));
            }
            (None, _) => lines.push(t!("restarted.no_directory").into_owned()),
        }
        lines.push(t!("restarted.below").into_owned());
        Some(lines)
    }

    /// The user closes the line, as the first key typed into the pane does.
    pub(super) fn close_restarted(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        if let Some(words) = self.restarted_words(pane) {
            crate::closing::keep(words.join(" "), cx);
            self.restarted.remove(&pane);
            self.update_sidebar(cx);
            cx.notify();
        }
    }

    /// The line in a pane opened anew after a restart of the machine, until
    /// it is used.
    pub(super) fn restarted_line(&self, pane: PaneId) -> Option<Stateful<Div>> {
        let words = self.restarted_words(pane)?;
        let weak = self.weak.clone();
        let selector = format!("pane-restarted-close-{pane}");
        let close = crate::closing::control(selector, move |_, _, cx| {
            let _ = weak.update(cx, |this, cx| this.close_restarted(pane, cx));
        });
        let mut words = words.into_iter();
        let title = words.next()?;
        let what = words.next()?;
        let rest: Vec<String> = words.collect();
        let (place, below) = match rest.as_slice() {
            [said, path, below] => (
                div().child(said.clone()).child(
                    div()
                        .debug_selector(move || format!("pane-restarted-directory-{pane}"))
                        .font_family(theme::MONO_FONT)
                        .text_color(rgb(theme::TEXT))
                        .child(path.clone()),
                ),
                below.clone(),
            ),
            [said, below] => (div().child(said.clone()), below.clone()),
            _ => return None,
        };
        Some(
            div()
                .id(("pane-restarted", pane.0 as usize))
                .debug_selector(move || format!("pane-restarted-{pane}"))
                // It lies over the lower part of the terminal and takes no
                // room from it: when it goes at the first key, nothing of
                // the terminal moves, and the program is not told of a new
                // size. A shell that starts anew writes at the top.
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                // In a small pane the line takes at most half of it, as the
                // words about a failed connection do: the title stays, the
                // rest scrolls, and the shell above stays in view.
                .max_h(relative(0.5))
                .flex()
                .flex_col()
                .px(theme::m(theme::PAD))
                .py(theme::m(theme::PAD_SMALL))
                .border_t_1()
                .border_color(rgb(theme::WAITING))
                .bg(rgb(theme::SURFACE_RAISED))
                .text_color(rgb(theme::TEXT))
                .font_family(theme::PROSE_FONT)
                .text_size(theme::m(theme::PROSE_SIZE))
                .line_height(theme::m(theme::PROSE_LINE))
                .child(
                    crate::closing::row(
                        div()
                            .debug_selector(move || format!("pane-restarted-title-{pane}"))
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                        close,
                    )
                    .flex_none(),
                )
                .child(
                    div()
                        .id(("pane-restarted-rest", pane.0 as usize))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(div().child(what))
                        .child(place)
                        .child(div().text_color(rgb(theme::TEXT_MUTED)).child(below)),
                ),
        )
    }
}
