//! One line with its Enter at the prompt of a shell (`docs/SPEC.md`, "Was in
//! einem offenen Pane ohne Frage geht"; the owner's word of 31 December
//! 2026: in an open pane only the hard list asks).
//!
//! There is no second judgment here and no second way into the pane: where
//! the shell waits at its prompt, such a `write_text` **is** a
//! `run_command` with that line, and goes on as one from here: the same
//! judge, the same place and floor, the same hard list, the same question,
//! the same way it is carried out. That one empties the input line first, so
//! what runs is what was judged, and never the rest of something that stood
//! there already.
//!
//! Everything else stays what it was: the call is judged and asked about as
//! text with a key in it. So a text of more than one line, one with a control
//! character, and every pane where nobody can say that a shell waits.

use mimir_proto::control::Tool;
use tokio::time::timeout;

use super::super::{valid, Gate, Refusal};

/// The command this call would be: one line and one carriage return, at its
/// end. A line feed is a key of its own to a shell, so it is no such end.
fn command_of(tool: &Tool) -> Option<Tool> {
    let Tool::WriteText { pane, text } = tool else {
        return None;
    };
    let line = text.strip_suffix('\r')?;
    let is_one_line = !line
        .chars()
        .any(|character| character.is_control() || matches!(character, '\u{2028}' | '\u{2029}'));
    let command = Tool::RunCommand {
        pane: *pane,
        command: line.to_owned(),
    };
    // Not empty and not too long, by the rule for every command.
    (is_one_line && valid(&command).is_ok()).then_some(command)
}

impl Gate {
    /// The command a call of a client is where the user lets AI clients work
    /// and the shell of the pane waits at its prompt; `None` for every other
    /// call. Refused where the text itself is: what is refused as text does
    /// not become a command by its Enter.
    pub(in crate::access) async fn as_a_command(
        &self,
        tool: &Tool,
    ) -> Result<Option<Tool>, Refusal> {
        let Some(command) = command_of(tool) else {
            return Ok(None);
        };
        let Some(pane) = tool.pane().filter(|pane| self.is_open_pane(*pane)) else {
            return Ok(None);
        };
        let patience = self.state().remotes_patience;
        let waits = timeout(patience, self.executor.shell_waits(pane))
            .await
            .ok()
            .flatten();
        if waits != Some(true) {
            return Ok(None);
        }
        self.judge(tool).await?;
        // The host was asked meanwhile: the user may have said no.
        Ok(self.is_open_pane(pane).then_some(command))
    }

    /// Whether this pane is an open one right now: the user's one switch is
    /// on, the pane is in auto mode, the standing approvals count, and nobody
    /// doubts whether another window has isolated it.
    fn is_open_pane(&self, pane: u64) -> bool {
        // Auto mode first: that look ends what a locked vault ends.
        if !self.auto_mode(pane) || !self.standing_counts() {
            return false;
        }
        let state = self.state();
        state.is_open() && !state.is_in_doubt(pane)
    }
}
