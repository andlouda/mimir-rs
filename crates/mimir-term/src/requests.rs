//! What the grid library reports while it parses, and what of it is passed
//! on to the owner of a terminal.

use std::sync::{Arc, Mutex, PoisonError};

use alacritty_terminal::event::{Event, EventListener};

use crate::limits::{cut, MAX_TITLE};

/// What waits for the owner, in the order it was reported.
#[derive(Default)]
struct Waiting {
    events: Vec<Event>,
    /// Where the title stands in `events`, if one waits.
    title: Option<usize>,
    /// A bell waits already.
    bell: bool,
}

/// Collects what the terminal library reports while it parses.
///
/// Of the titles a program sets in one piece of output only the last is
/// kept, and of its bells one: a program can ask for either with a few
/// bytes, over and over, and each title would be a text of its own in the
/// list (finding T-2 of the audit of the terminal of 24 December 2026).
#[derive(Clone, Default)]
pub(crate) struct Requests(Arc<Mutex<Waiting>>);

impl Requests {
    pub(crate) fn take(&self) -> Vec<Event> {
        let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *waiting).events
    }
}

impl EventListener for Requests {
    fn send_event(&self, event: Event) {
        let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let event = match event {
            // Cut already where it was set; a title the library hands
            // out from elsewhere is cut here.
            Event::Title(mut title) => {
                cut(&mut title, MAX_TITLE);
                Event::Title(title)
            }
            Event::Bell if waiting.bell => return,
            Event::Bell => {
                waiting.bell = true;
                Event::Bell
            }
            event @ (Event::PtyWrite(_)
            | Event::ResetTitle
            | Event::ClipboardStore(..)
            | Event::ColorRequest(..)
            | Event::TextAreaSizeRequest(_)) => event,
            // Reading the clipboard is never allowed; the rest is about
            // redrawing, which the owner decides by itself.
            _ => return,
        };
        if matches!(event, Event::Title(_) | Event::ResetTitle) {
            if let Some(at) = waiting.title {
                waiting.events[at] = event;
                return;
            }
            waiting.title = Some(waiting.events.len());
        }
        waiting.events.push(event);
    }
}
