//! How what a tool gave is printed: how much of it there is, never what it
//! is. Terminal content, the user's names and what a host said do not
//! belong where `Debug` output ends up.

use std::fmt;

use super::Carried;

impl fmt::Debug for Carried {
    /// Says how much text there is, not what it is: terminal content does
    /// not belong where `Debug` output ends up.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Carried::Done => formatter.write_str("Done"),
            // Fixed words, numbers and ids: nothing of a pane.
            Carried::Changed(change) => formatter.debug_tuple("Changed").field(change).finish(),
            Carried::Content {
                pane,
                text,
                complete,
                marker,
            } => formatter
                .debug_struct("Content")
                .field("pane", pane)
                .field("bytes", &text.len())
                .field("complete", complete)
                .field("marker", marker)
                .finish(),
            Carried::Opened { pane } => formatter
                .debug_struct("Opened")
                .field("pane", pane)
                .finish(),
            // Their names are the user's words: how many, not which.
            Carried::Profiles(profiles) => formatter
                .debug_struct("Profiles")
                .field("count", &profiles.len())
                .finish(),
            Carried::HostSessions {
                connected,
                sessions,
            } => formatter
                .debug_struct("HostSessions")
                .field("connected", connected)
                .field("count", &sessions.len())
                .finish(),
            // Whether there is an agent, not where it works.
            Carried::Agent { pane, known, agent } => formatter
                .debug_struct("Agent")
                .field("pane", pane)
                .field("known", known)
                .field("found", &agent.is_some())
                .finish(),
            // How many wait, not where.
            Carried::Inbox(waiting) => formatter
                .debug_struct("Inbox")
                .field("count", &waiting.len())
                .finish(),
            // Their names are the user's words: how many, not which.
            Carried::Folders(folders) => formatter
                .debug_struct("Folders")
                .field("count", &folders.len())
                .finish(),
            Carried::FolderCreated { .. } => formatter.write_str("FolderCreated"),
            // How many, not what they say.
            Carried::Record {
                pane,
                entries,
                complete,
            } => formatter
                .debug_struct("Record")
                .field("pane", pane)
                .field("count", &entries.len())
                .field("complete", complete)
                .finish(),
            // Where they lead may name a host inside the user's network:
            // how many, not which.
            Carried::Forwards(forwards) => formatter
                .debug_struct("Forwards")
                .field("count", &forwards.len())
                .finish(),
            // The names of their directories come from a host: how many,
            // not which.
            Carried::AgentSessions {
                connected,
                readable,
                sessions,
                more,
                marks_unknown,
            } => formatter
                .debug_struct("AgentSessions")
                .field("connected", connected)
                .field("readable", readable)
                .field("count", &sessions.len())
                .field("more", more)
                .field("marks_unknown", marks_unknown)
                .finish(),
            Carried::Resumed {
                pane,
                typed,
                was_open,
            } => formatter
                .debug_struct("Resumed")
                .field("pane", pane)
                .field("typed", typed)
                .field("was_open", was_open)
                .finish(),
        }
    }
}
