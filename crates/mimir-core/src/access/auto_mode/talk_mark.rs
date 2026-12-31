//! What the log says of text and Enter that went to an agent without a
//! question: that it did ([`PANE_TALKING`]), and what said that the agent is
//! there (`docs/SPEC.md`, "Text und Enter an einen Agenten", the table). The
//! proof of this machine with the path the agent is installed at, or that a
//! host over SSH said so. Never a word of the text.

use mimir_proto::{AgentEvidence, AgentInFront};

/// How the entry of such a call begins what lets it through.
pub const PANE_TALKING: &str = "pane_talking";
const PROOF: &str = "proof";
const HOST: &str = "host";
/// The longest path that is named. A longer one is left out, not cut: half a
/// path names another file.
const MOST_OF_A_PATH: usize = 256;

/// What let such a call through, as [`read_talk_mark`] reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TalkMark {
    /// Proven on this machine; the path where it could be named.
    Proof(Option<String>),
    /// A host over SSH said it.
    HostSays,
}

impl TalkMark {
    pub(super) fn of(agent: &AgentInFront) -> Self {
        match agent.evidence {
            AgentEvidence::Proof => Self::Proof(agent.path.clone().filter(|path| is_path(path))),
            AgentEvidence::HostSays => Self::HostSays,
        }
    }

    /// `allowed_by` of the entry.
    pub(in crate::access) fn word(&self) -> String {
        match self {
            Self::Proof(Some(path)) => format!("{PANE_TALKING}:{PROOF}:{path}"),
            Self::Proof(None) => format!("{PANE_TALKING}:{PROOF}"),
            Self::HostSays => format!("{PANE_TALKING}:{HOST}"),
        }
    }
}

/// A path as the log takes it: whole, and of characters that stand for
/// themselves in its lines and on a screen.
fn is_path(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= MOST_OF_A_PATH
        && path
            .bytes()
            .all(|byte| (byte.is_ascii_graphic() || byte == b' ') && !matches!(byte, b'"' | b'\\'))
}

/// What `allowed_by` of an entry says, if it is one of these.
pub fn read_talk_mark(by: &str) -> Option<TalkMark> {
    let kind = by.strip_prefix(PANE_TALKING)?.strip_prefix(':')?;
    if kind == HOST {
        return Some(TalkMark::HostSays);
    }
    let path = kind.strip_prefix(PROOF)?;
    if path.is_empty() {
        return Some(TalkMark::Proof(None));
    }
    let path = path.strip_prefix(':').filter(|path| is_path(path))?;
    Some(TalkMark::Proof(Some(path.to_owned())))
}

#[cfg(test)]
mod tests {
    use super::{read_talk_mark, TalkMark};

    /// The production change this fails for: a mark the log writes and does
    /// not read again, or a path in it that ends its line in the log early.
    #[test]
    fn what_is_written_reads_the_same_and_nothing_else_does() {
        let path = Some("/usr/bin/codex".to_owned());
        for mark in [
            TalkMark::Proof(path),
            TalkMark::Proof(None),
            TalkMark::HostSays,
        ] {
            assert_eq!(read_talk_mark(&mark.word()), Some(mark));
        }
        for by in [
            "pane_talking",
            "pane_talking:",
            "pane_talking:hosts",
            "pane_talking:proof:",
            "pane_talking:proof:codex",
            "pane_talking:proof:/a\"b",
            "pane_talking:proof:/a\\b",
            "pane_talking:proof:/a\nb",
            "pane_auto",
        ] {
            assert_eq!(read_talk_mark(by), None, "{by}");
        }
    }
}
