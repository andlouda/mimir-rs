//! Every deadline of the log and of the end of the program, in one place
//! (`docs/SPEC.md`, "Beenden mit Frist" and "Was der Nutzer am Zugang der KI
//! ändert"; finding C9 of the review of 24 December 2026).
//!
//! They were set where each was used, and did not fit each other: an entry
//! waited three seconds for a log somebody else held, and the step of the
//! end that writes such entries had two. With the log held by a Mimir that
//! was stopped, every end was "missed" and the closing entries of the
//! clients were cut.
//!
//! What has to hold among them is checked when the crate is built (the
//! `const` blocks at the end): whoever changes one number is told which
//! other one it breaks.
//!
//! | What | How long | Why |
//! | --- | --- | --- |
//! | One entry waits for the log | [`LOG_ENTRY`], 3 s | another Mimir holds the lock for one line; longer means it stands still |
//! | An entry behind one that gave up | [`LOG_ENTRY_BEHIND`], 250 ms | the lock was somebody else's for a whole patience a moment ago: tried, not waited for |
//! | ... for this long after that | [`LOG_HELD_MEMORY`], 30 s | then one entry waits its whole patience again |
//! | End: the last changes of the access of clients | [`END_CHANGES`], 4 s | one entry that waits its whole patience, and the rest behind it |
//! | End: the clients hear of it | [`END_CLIENTS`], 4 s | their closing entries go into the same log |
//! | End: the test interface | [`END_TEST`], 1 s | no log |
//! | End: the panes, inside the core | [`END_PANES`], 6 s | a program is killed after two, a tmux client gets five |
//! | End: the hosts, inside the core | [`END_HOSTS`], 5 s | `ssh -O exit`, asked of this machine |
//! | End: the core as a whole | [`END_CORE`], 12 s | panes and hosts and a second to spare |
//! | End: threads with a file | [`END_THREADS`], 1 s | what is left of the runtime |
//! | End: the note that it was missed | [`END_NOTE`], 500 ms | the disk may be what was slow |
//! | The whole end at most | [`END_WHOLE`], 22.5 s | the sum of the steps |

use std::time::Duration;

/// How long an entry waits for the log at most, for the threads of this
/// program and for other programs together.
pub const LOG_ENTRY: Duration = Duration::from_secs(3);
/// How long an entry waits for the lock of another program that kept it for
/// a whole [`LOG_ENTRY`] within the last [`LOG_HELD_MEMORY`]: it is tried,
/// so that the log is used again the moment it is free, but ten entries in
/// a row do not wait thirty seconds.
pub const LOG_ENTRY_BEHIND: Duration = Duration::from_millis(250);
/// For how long after an entry gave up the next ones wait only
/// [`LOG_ENTRY_BEHIND`].
pub const LOG_HELD_MEMORY: Duration = Duration::from_secs(30);

/// How long the last changes about the access of clients get to be written,
/// before anything else ends.
pub const END_CHANGES: Duration = Duration::from_secs(4);
/// How long the clients of AI access get to hear that Mimir ends, and their
/// last entries to be written.
pub const END_CLIENTS: Duration = Duration::from_secs(4);
/// The same for the test interface, which writes no entry.
pub const END_TEST: Duration = Duration::from_secs(1);
/// How long the panes get to end when the core stops: a program that does
/// not end at a hangup is killed after two seconds, and a tmux client gets
/// five to hand over what was typed.
pub const END_PANES: Duration = Duration::from_secs(6);
/// How long the connections to all hosts get to end after that.
pub const END_HOSTS: Duration = Duration::from_secs(5);
/// How long the core gets as a whole.
pub const END_CORE: Duration = Duration::from_secs(12);
/// How long threads that read or write a file get after that.
pub const END_THREADS: Duration = Duration::from_secs(1);
/// How long writing the note of a missed end may take.
pub const END_NOTE: Duration = Duration::from_millis(500);
/// The longest an end takes: every step at its deadline.
pub const END_WHOLE: Duration = Duration::from_millis(
    (END_CHANGES.as_millis()
        + END_CLIENTS.as_millis()
        + END_TEST.as_millis()
        + END_CORE.as_millis()
        + END_THREADS.as_millis()
        + END_NOTE.as_millis()) as u64,
);

/// How many entries behind one that gave up fit into a step of the end
/// beside it.
const ENTRIES_BEHIND: u128 = 3;

// A step that writes into the log outlasts one entry that waits its whole
// patience and a few behind it: a log somebody keeps does not make the end
// miss by itself.
const _: () = assert!(
    END_CHANGES.as_millis()
        >= LOG_ENTRY.as_millis() + ENTRIES_BEHIND * LOG_ENTRY_BEHIND.as_millis()
);
const _: () = assert!(
    END_CLIENTS.as_millis()
        >= LOG_ENTRY.as_millis() + ENTRIES_BEHIND * LOG_ENTRY_BEHIND.as_millis()
);
// The core ends within what the window gives it.
const _: () = assert!(END_CORE.as_millis() > END_PANES.as_millis() + END_HOSTS.as_millis());
// An entry behind one that gave up waits less than one that waits.
const _: () = assert!(LOG_ENTRY_BEHIND.as_millis() < LOG_ENTRY.as_millis());
const _: () = assert!(LOG_HELD_MEMORY.as_millis() > LOG_ENTRY.as_millis());
