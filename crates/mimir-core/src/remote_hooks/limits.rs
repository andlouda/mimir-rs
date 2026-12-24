//! The limits of a forwarded hook socket, by pane and by kind of line
//! (audit finding M4 of the hooks).
//!
//! One socket serves all panes of a connection to a host. With one limit
//! for the whole socket, a burst of one busy agent turned away the lines
//! of every other pane, a `Stop` or a `SubagentStop` among them, and the
//! checks of calls nobody objected to. So:
//!
//! - **By pane.** Each pane has room for [`PANE_LINES_PER_SECOND`] lines
//!   of events and of the record in a second; what is beyond is lost for
//!   that pane alone, and counted for it. Lines that name no pane of the
//!   host share [`UNKNOWN_LINES_PER_SECOND`].
//! - **A short queue.** A line that was read waits up to
//!   [`QUEUE_PATIENCE`] for a place instead of being turned away at the
//!   door; at most [`HELD_CONNECTIONS`] connections are read or wait at
//!   once. The sender on the host gives up after two seconds, so the
//!   queue is shorter than that.
//! - **Checks have places of their own** ([`CHECK_SLOTS`] beside
//!   [`EVENT_SLOTS`]): events cannot starve the checks, nor the checks
//!   the events. How many checks one pane may ask in a second stays the
//!   checker's bound.
//!
//! - **A rate at the door, before anything else** (review finding AS-8):
//!   at most [`DOOR_LINES_PER_SECOND`] connections a second are read at
//!   all; one beyond is answered `ask rate` unread and costs the core
//!   nothing. Which pane a mark names is asked of the core once in
//!   [`MARK_KNOWN_FOR`] and remembered here ([`Marks`]), and a mark that
//!   is not remembered is looked up only within the room of the lines of
//!   no pane. A loss is told to the core once a second per pane, with its
//!   count ([`Rates::lost`]). So a flood costs the core's queue a bounded
//!   number of messages a second, whatever it sends.
//!
//! What a process of the user on the host can still do: it can name the
//! mark of any pane of that host (the mark stands in the environment of
//! the pane's programs) and so spend that pane's 50 lines a second, up to
//! what the door admits. The lines of that pane that are lost then are
//! counted for it, and the pane says so; nothing of another host, of this
//! machine or of a permission is reached.
//!
//! What is lost is told to the core for the pane it was for
//! (`CoreLink::lost_remote`): from then on the hook state of that pane is
//! in doubt ([`crate::hooks::reconcile`]), and the pane says how many
//! lines were lost.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use mimir_proto::PaneId;

use crate::pane_mark::PaneMark;

/// Connections of one forwarded socket that are read or wait for a place
/// at once. A further one is answered `ask rate` unread.
pub const HELD_CONNECTIONS: usize = 32;
/// Lines of events and of the record that are worked on at once.
pub const EVENT_SLOTS: usize = 8;
/// Checks that are judged at once.
pub const CHECK_SLOTS: usize = 8;
/// How long a line that was read waits for its place.
pub const QUEUE_PATIENCE: Duration = Duration::from_millis(750);
/// Lines of events and of the record one pane has room for in a second.
pub const PANE_LINES_PER_SECOND: u32 = 50;
/// Lines that name no pane of the host, all together, in a second.
pub const UNKNOWN_LINES_PER_SECOND: u32 = 50;
/// Connections one forwarded socket reads in a second, whatever they
/// say: eight panes' worth of lines. More are turned away unread.
pub const DOOR_LINES_PER_SECOND: u32 = 400;
/// For how long the pane of a mark is remembered before the core is
/// asked again.
pub const MARK_KNOWN_FOR: Duration = Duration::from_secs(5);
/// Of how many panes the lines of the running second are counted.
const MAX_PANES: usize = 256;
/// How far into a line its kind and its mark are looked for.
const HEAD_BYTES: usize = 256;

/// What a line is, for its place in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineKind {
    /// A check of the checking hook, which waits for its verdict.
    Check,
    /// An event or a line of the record.
    Other,
}

/// The kind of a line, by its start: a line that names `check` there asks
/// for a verdict. Whether it is a check that can be read is for the reader
/// of checks to say; this only finds its queue.
pub(crate) fn kind_of(line: &[u8]) -> LineKind {
    let head = &line[..line.len().min(HEAD_BYTES)];
    if head.windows(8).any(|window| window == b"\"check\":") {
        LineKind::Check
    } else {
        LineKind::Other
    }
}

/// The mark a line names at its start, as Mimir's senders write it
/// (`"mark":"<digits>"`). `None` for any other form: such a line counts
/// with the lines of no pane. Only for the limits; the readers of the
/// lines read the mark again by their own strict rules.
pub(crate) fn mark_in(line: &[u8]) -> Option<PaneMark> {
    const KEY: &[u8] = b"\"mark\":\"";
    let head = &line[..line.len().min(HEAD_BYTES)];
    let at = head.windows(KEY.len()).position(|window| window == KEY)?;
    let rest = &head[at + KEY.len()..];
    let end = rest.iter().position(|byte| *byte == b'"')?;
    PaneMark::parse(std::str::from_utf8(&rest[..end]).ok()?)
}

/// The lines of one second.
#[derive(Debug, Clone, Copy)]
struct Second {
    since: Instant,
    taken: u32,
}

impl Second {
    fn take(&mut self, now: Instant, most: u32) -> bool {
        if now.duration_since(self.since) >= Duration::from_secs(1) {
            *self = Second {
                since: now,
                taken: 0,
            };
        }
        if self.taken >= most {
            return false;
        }
        self.taken += 1;
        true
    }
}

/// The rate at the door of one socket.
#[derive(Debug, Default)]
pub(crate) struct Door(Option<Second>);

impl Door {
    /// Whether one more connection may be read now.
    pub(crate) fn take(&mut self, now: Instant) -> bool {
        self.0
            .get_or_insert(Second {
                since: now,
                taken: 0,
            })
            .take(now, DOOR_LINES_PER_SECOND)
    }
}

/// Which pane of the host each mark names, as the core said it not long
/// ago. Only the marks that lines named; at most [`MAX_PANES`].
#[derive(Debug, Default)]
pub(crate) struct Marks {
    known: HashMap<String, (Option<PaneId>, Instant)>,
}

impl Marks {
    /// The pane of this mark, if the core was asked within
    /// [`MARK_KNOWN_FOR`]: `Some(None)` for a mark that names no pane.
    pub(crate) fn get(&self, mark: &str, now: Instant) -> Option<Option<PaneId>> {
        let (pane, at) = self.known.get(mark)?;
        (now.duration_since(*at) < MARK_KNOWN_FOR).then_some(*pane)
    }

    /// The core said which pane this mark names.
    pub(crate) fn put(&mut self, mark: &str, pane: Option<PaneId>, now: Instant) {
        if self.known.len() >= MAX_PANES {
            self.known
                .retain(|_, (_, at)| now.duration_since(*at) < MARK_KNOWN_FOR);
        }
        if self.known.len() < MAX_PANES {
            self.known.insert(mark.to_owned(), (pane, now));
        }
    }
}

/// What was lost of a pane and not told yet.
#[derive(Debug, Clone, Copy)]
struct Untold {
    told: Instant,
    lines: u32,
}

/// How many lines each pane of one socket sent in the running second, and
/// what each lost.
#[derive(Debug, Default)]
pub(crate) struct Rates {
    panes: HashMap<PaneId, Second>,
    unknown: Option<Second>,
    untold: HashMap<Option<PaneId>, Untold>,
}

impl Rates {
    /// A line of this pane (`None`: of no pane) was lost. `Some` with how
    /// many were lost since the core was told last, if it is to be told
    /// now: at once for the first, then at most once a second. What is
    /// lost after the last telling is told with the next loss.
    pub(crate) fn lost(&mut self, pane: Option<PaneId>, now: Instant) -> Option<u32> {
        if !self.untold.contains_key(&pane) && self.untold.len() >= MAX_PANES {
            return None;
        }
        match self.untold.get_mut(&pane) {
            Some(untold) => {
                untold.lines = untold.lines.saturating_add(1);
                if now.duration_since(untold.told) < Duration::from_secs(1) {
                    return None;
                }
                let lines = untold.lines;
                *untold = Untold {
                    told: now,
                    lines: 0,
                };
                Some(lines)
            }
            None => {
                self.untold.insert(
                    pane,
                    Untold {
                        told: now,
                        lines: 0,
                    },
                );
                Some(1)
            }
        }
    }

    /// Whether one more line of this pane (`None`: of no pane of the
    /// host) may be taken now.
    pub(crate) fn take(&mut self, pane: Option<PaneId>, now: Instant) -> bool {
        let new = Second {
            since: now,
            taken: 0,
        };
        let Some(pane) = pane else {
            return self
                .unknown
                .get_or_insert(new)
                .take(now, UNKNOWN_LINES_PER_SECOND);
        };
        if !self.panes.contains_key(&pane) && self.panes.len() >= MAX_PANES {
            // Seconds that are over count nothing any more.
            self.panes
                .retain(|_, second| now.duration_since(second.since) < Duration::from_secs(1));
            if self.panes.len() >= MAX_PANES {
                return false;
            }
        }
        self.panes
            .entry(pane)
            .or_insert(new)
            .take(now, PANE_LINES_PER_SECOND)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARK: &str = "0123456789abcdef0123456789abcdef";

    // Fails if `Rates::take` counts all panes together again (one `Second`
    // for the socket): the flood of pane 1 would then take the room of
    // pane 2, which is finding M4.
    #[test]
    fn the_flood_of_one_pane_leaves_the_room_of_another() {
        let start = Instant::now();
        let mut rates = Rates::default();
        for _ in 0..PANE_LINES_PER_SECOND {
            assert!(rates.take(Some(PaneId(1)), start));
        }
        assert!(!rates.take(Some(PaneId(1)), start));
        // Another pane, and the lines of no pane, have their own room.
        assert!(rates.take(Some(PaneId(2)), start));
        for _ in 0..UNKNOWN_LINES_PER_SECOND {
            assert!(rates.take(None, start));
        }
        assert!(!rates.take(None, start));
        assert!(rates.take(Some(PaneId(2)), start));
        // A second later there is room again.
        assert!(!rates.take(Some(PaneId(1)), start + Duration::from_millis(999)));
        assert!(rates.take(Some(PaneId(1)), start + Duration::from_secs(1)));
        assert!(rates.take(None, start + Duration::from_secs(1)));
    }

    // Review finding AS-8. Fails without `Door` in `serve`, without
    // `Marks` (every line asked the core for its pane) and without the
    // pace of `Rates::lost` (every lost line was a message to the core):
    // a flood of a thousand lines in one second costs the core's queue a
    // handful of messages, not two thousand.
    #[test]
    fn a_flood_costs_the_core_a_bounded_number_of_messages() {
        let start = Instant::now();
        let (mut door, mut marks, mut rates) = (Door::default(), Marks::default(), Rates::default());
        let (mut read, mut asked_core, mut told_core) = (0_u32, 0_u32, 0_u32);
        for _ in 0..1000 {
            // The door, before anything is read.
            if !door.take(start) {
                continue;
            }
            read += 1;
            // Which pane: asked of the core once, then remembered.
            let pane = match marks.get(MARK, start) {
                Some(pane) => pane,
                None => {
                    asked_core += 1;
                    marks.put(MARK, Some(PaneId(1)), start);
                    Some(PaneId(1))
                }
            };
            if !rates.take(pane, start) && rates.lost(pane, start).is_some() {
                told_core += 1;
            }
        }
        assert_eq!(read, DOOR_LINES_PER_SECOND);
        assert_eq!(asked_core, 1);
        assert_eq!(told_core, 1);
        // A second later the losses since are told, with their number.
        assert!(!rates.take(Some(PaneId(1)), start));
        let later = start + Duration::from_secs(1);
        assert!(rates.take(Some(PaneId(1)), later));
        for _ in 0..PANE_LINES_PER_SECOND {
            let _ = rates.take(Some(PaneId(1)), later);
        }
        let untold = DOOR_LINES_PER_SECOND - PANE_LINES_PER_SECOND - 1;
        assert_eq!(rates.lost(Some(PaneId(1)), later), Some(untold + 1));
        // What the core said of a mark is asked again after a while.
        assert_eq!(marks.get(MARK, start + MARK_KNOWN_FOR), None);
        assert_eq!(marks.get("unknown", start), None);
    }

    // Fails if `kind_of` sends every line to one queue (always `Other`):
    // then events can starve the checks again.
    #[test]
    fn a_check_and_an_event_are_told_apart_by_their_start_and_the_mark_is_found() {
        let event =
            format!(r#"{{"v":1,"mark":"{MARK}","event":{{"hook_event_name":"Stop"}}}}"#);
        let check = format!(
            r#"{{"v":1,"mark":"{MARK}","check":{{"tool_name":"Bash","tool_input":{{"command":"ls"}}}}}}"#
        );
        assert_eq!(kind_of(event.as_bytes()), LineKind::Other);
        assert_eq!(kind_of(check.as_bytes()), LineKind::Check);
        assert_eq!(kind_of(b""), LineKind::Other);
        let mark = PaneMark::parse(MARK);
        assert!(mark.is_some());
        assert_eq!(mark_in(event.as_bytes()), mark);
        assert_eq!(mark_in(check.as_bytes()), mark);
        // No mark, a mark of another form, a mark that does not end.
        for line in [
            r#"{"v":1,"event":{}}"#.to_owned(),
            r#"{"v":1,"mark":"XYZ","event":{}}"#.to_owned(),
            format!(r#"{{"v":1,"mark":"{MARK}"#),
            String::new(),
        ] {
            assert_eq!(mark_in(line.as_bytes()), None, "{line}");
        }
    }
}
