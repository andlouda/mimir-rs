//! What the grid library reports while it parses, and what of it is passed
//! on to the owner of a terminal.

use std::sync::{Arc, Mutex, PoisonError};

use alacritty_terminal::event::{Event, EventListener};

use crate::limits::{cut, MAX_ANSWER, MAX_TITLE};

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

/// Whether `answer` is one of the answers a terminal gives to a query of
/// the program, by its form alone:
///
/// - a control sequence of digits and semicolons, with `?` or `>` before
///   them or `$` behind them at most, ending in one of `c` (who the
///   terminal is), `n` and `R` (state, place of the cursor), `y` (a
///   mode), `t` (size) and `u` (keyboard);
/// - a colour: `OSC`, digits and semicolons, `rgb:` with three times four
///   hexadecimal digits, ended by a bell or by `ESC \`.
///
/// What goes to the program as an answer is typed into it. Every answer of
/// the library (0.26.0) has one of these forms, and none carries text the
/// program chose or the end of a line. That held by the pinned version
/// alone; with this list, an update of the library that adds an answer of
/// another kind (the title, the settings of the terminal, the name of a
/// key) does not reach a program before somebody decided that it may
/// (finding T-10 of the audit of the terminal of 24 December 2026).
pub(crate) fn is_known_answer(answer: &[u8]) -> bool {
    if answer.len() > MAX_ANSWER {
        return false;
    }
    match answer {
        [0x1B, b'[', rest @ ..] => is_sequence_answer(rest),
        [0x1B, b']', rest @ ..] => is_colour_answer(rest),
        _ => false,
    }
}

/// The part of a control sequence behind `ESC [`.
fn is_sequence_answer(rest: &[u8]) -> bool {
    let Some((last, numbers)) = rest.split_last() else {
        return false;
    };
    if !matches!(last, b'c' | b'n' | b'R' | b'y' | b't' | b'u') {
        return false;
    }
    let numbers = match numbers {
        [b'?' | b'>', numbers @ ..] => numbers,
        numbers => numbers,
    };
    let numbers = match numbers {
        [numbers @ .., b'$'] => numbers,
        numbers => numbers,
    };
    numbers
        .iter()
        .all(|byte| byte.is_ascii_digit() || *byte == b';')
}

/// The part of the answer to a question for a colour behind `ESC ]`.
fn is_colour_answer(rest: &[u8]) -> bool {
    let rest = match rest {
        [rest @ .., 0x07] | [rest @ .., 0x1B, b'\\'] => rest,
        _ => return false,
    };
    let Some(at) = rest.windows(5).position(|window| window == b";rgb:") else {
        return false;
    };
    let (numbers, colour) = (&rest[..at], &rest[at + 5..]);
    let numbered = !numbers.is_empty()
        && numbers
            .iter()
            .all(|byte| byte.is_ascii_digit() || *byte == b';');
    let mut parts = colour.split(|byte| *byte == b'/');
    let coloured = (0..3).all(|_| {
        parts
            .next()
            .is_some_and(|part| part.len() == 4 && part.iter().all(u8::is_ascii_hexdigit))
    }) && parts.next().is_none();
    numbered && coloured
}

#[cfg(test)]
mod tests {
    use super::is_known_answer;

    #[test]
    fn the_answers_of_the_library_are_known() {
        for answer in [
            &b"\x1b[?6c"[..],
            b"\x1b[>0;2600;1c",
            b"\x1b[0n",
            b"\x1b[24;80R",
            b"\x1b[?2026;2$y",
            b"\x1b[4;1$y",
            b"\x1b[8;24;80t",
            b"\x1b[4;480;640t",
            b"\x1b[?0u",
            b"\x1b]10;rgb:ffff/ffff/ffff\x07",
            b"\x1b]4;17;rgb:0000/8080/ffff\x1b\\",
        ] {
            assert!(is_known_answer(answer), "{:?}", answer.escape_ascii());
        }
    }

    /// Fails without the list: `Event::PtyWrite` passed on as it comes.
    #[test]
    fn what_carries_text_or_another_end_is_no_answer() {
        for answer in [
            &b""[..],
            b"\x1b",
            b"\x1b[",
            // The title, as xterm reports it.
            b"\x1b]lrm -rf ~\x1b\\",
            b"\x1b]Lname\x1b\\",
            // Settings and names of keys (DECRQSS, XTGETTCAP).
            b"\x1bP1$r0m\x1b\\",
            b"\x1bP1+r544e=787465726d\x1b\\",
            // The name of the terminal (XTVERSION) and an answerback.
            b"\x1bP>|mimir 1\x1b\\",
            b"mimir",
            // A line end, a blank, a letter among the numbers.
            b"\x1b[0n\r",
            b"\x1b[0n\n",
            b"\x1b[1 q",
            b"\x1b[1a2R",
            b"\x1b[1;2H",
            // A colour that is none.
            b"\x1b]10;rgb:ffff/ffff\x07",
            b"\x1b]10;rgb:ffff/ffff/ffff/ffff\x07",
            b"\x1b]10;rgb:ffff/ffff/gggg\x07",
            b"\x1b]10;rgb:ffff/ffff/ffff",
            b"\x1b]10;rgb:ffff/ffff/ffff\x07\r",
            b"\x1b]52;c;aGk=\x07",
            b"\x1b];rgb:ffff/ffff/ffff\x07",
        ] {
            assert!(!is_known_answer(answer), "{:?}", answer.escape_ascii());
        }
        let long = [&b"\x1b["[..], &[b'1'; 80], b"n"].concat();
        assert!(!is_known_answer(&long), "an answer has a length");
    }
}
