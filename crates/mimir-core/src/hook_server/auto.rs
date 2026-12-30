//! Auto mode of a pane for the checking hook of the agent in it
//! (`docs/SPEC.md`, "Automodus eines Panes", "Hooks").
//!
//! The gate says whether the pane is in auto mode; the rules say what that
//! leaves out ([`crate::guard::verdict_in_auto`]): the question about `rm`
//! below the working directory and about another machine, and nothing else.
//! Without a gate, and where it does not say so in time, no pane is.

use std::sync::Arc;
use std::time::Duration;

use mimir_proto::PaneId;
use tokio::time::timeout;

use crate::access::hooks_may_leave_out;
use crate::guard::{Decision, Verdict};

/// How long the gate may take. The hook waits 2.5 seconds for everything,
/// and the call is judged twice.
const PATIENCE: Duration = Duration::from_millis(400);

/// Whether a question is one auto mode can leave out at all.
pub(super) fn is_liftable(verdict: &Verdict) -> bool {
    verdict.decision == Decision::Ask && matches!(verdict.rule, "rm" | "remote")
}

/// Who says whether a pane is in auto mode.
type Says = Arc<dyn Fn(u64) -> bool + Send + Sync>;

/// The gate of the process, or what a test says.
#[derive(Clone)]
pub(super) struct AutoOf(Says);

impl Default for AutoOf {
    fn default() -> Self {
        Self(Arc::new(hooks_may_leave_out))
    }
}

impl AutoOf {
    /// Asked away from the runtime: the gate reads its register for it.
    pub(super) async fn has(&self, pane: PaneId) -> bool {
        let says = Arc::clone(&self.0);
        let work = tokio::task::spawn_blocking(move || says(pane.0));
        matches!(timeout(PATIENCE, work).await, Ok(Ok(true)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::Checker;
    use super::*;
    use crate::guard::Call;

    fn bash(command: &str) -> Call {
        Call {
            tool: "Bash",
            fields: vec![("command", command.to_owned())],
        }
        .in_directory(Some("/home/dev/project"))
        .at_homes(["/home/dev"])
    }

    fn checker(in_auto: u64) -> Checker {
        Checker {
            auto: AutoOf(Arc::new(move |pane| pane == in_auto)),
            ..Checker::new(None)
        }
    }

    /// What the checker comes to for a pane, without the log.
    async fn verdict(checker: &Checker, command: &str, pane: u64) -> Verdict {
        let usual = checker.judge(bash(command), None).await;
        if is_liftable(&usual) && checker.auto.has(PaneId(pane)).await {
            checker.judge_as(bash(command), None, true).await
        } else {
            usual
        }
    }

    /// The production change this fails for: the hook asking in a pane in
    /// auto mode about what the owner wanted to run there, or leaving
    /// anything of the hard list out, or leaving it out in another pane.
    #[tokio::test]
    async fn the_hook_follows_auto_mode_of_its_pane_and_no_further() {
        let checker = checker(3);
        for command in ["rm -rf build", "rm notes.txt", "ssh build@host uptime"] {
            assert_eq!(verdict(&checker, command, 3).await, Verdict::AUTO, "{command}");
            let other = verdict(&checker, command, 4).await;
            assert_eq!(other.decision, Decision::Ask, "{command}");
        }
        for command in [
            "rm -rf /",
            "rm -rf ../x",
            "cd / && rm -rf etc",
            "ssh host 'rm -rf /'",
            "sudo ls",
            "mkfs.ext4 /dev/sda1",
        ] {
            let said = verdict(&checker, command, 3).await;
            assert_eq!(said.decision, Decision::Ask, "{command}");
        }
        let refused = verdict(&checker, "cat ~/.ssh/id_ed25519", 3).await;
        assert_eq!(refused, Verdict::deny("ssh_files"));
    }

    /// The production change this fails for: a place that does not open
    /// (every pattern in doubt) and auto mode leaving a question out.
    #[tokio::test]
    async fn where_the_patterns_are_in_doubt_nothing_is_left_out() {
        let checker = Checker {
            blind: true,
            ..checker(3)
        };
        assert_eq!(
            verdict(&checker, "rm -rf build", 3).await.decision,
            Decision::Ask
        );
    }
}
