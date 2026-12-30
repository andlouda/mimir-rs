//! Auto mode of a pane for the checking hook of the agent in it
//! (`docs/SPEC.md`, "Automodus eines Panes", "Hooks").
//!
//! **Switched off** ([`HOOKS_FOLLOW_AUTO_MODE`]) until the owner says
//! otherwise: then no pane is in auto mode here, and every hook is answered
//! as it was before there was auto mode.
//!
//! Switched on, the gate says whether the pane is in auto mode and whether
//! the call runs in or below the directory auto mode began in; the rules say
//! what that leaves out ([`crate::guard::verdict_in_auto`]): the question
//! about `rm` below the working directory and about another machine, and
//! nothing else. Without a gate, and where it does not say so in time, no
//! pane is.

use std::sync::Arc;
use std::time::Duration;

use mimir_proto::PaneId;
use tokio::time::timeout;

use crate::access::{hooks_may_leave_out, Reply};
use crate::guard::{Decision, Verdict, HOOKS_FOLLOW_AUTO_MODE};

/// How long the gate may take. The hook waits 2.5 seconds for everything,
/// and the call is judged twice.
const PATIENCE: Duration = Duration::from_millis(400);

/// Whether a question is one auto mode can leave out at all.
pub(super) fn is_liftable(verdict: &Verdict) -> bool {
    verdict.decision == Decision::Ask && matches!(verdict.rule, "rm" | "remote")
}

/// Who says whether the questions about a call in a pane, from this
/// directory, may be left out.
type Says = Arc<dyn Fn(u64, Option<String>) -> Reply<'static, bool> + Send + Sync>;

/// The gate of the process, or what a test says.
#[derive(Clone)]
pub(super) struct AutoOf {
    /// [`HOOKS_FOLLOW_AUTO_MODE`]; tests hold both ways.
    follows: bool,
    says: Says,
}

impl Default for AutoOf {
    fn default() -> Self {
        Self {
            follows: HOOKS_FOLLOW_AUTO_MODE,
            says: Arc::new(|pane, directory| Box::pin(hooks_may_leave_out(pane, directory))),
        }
    }
}

impl AutoOf {
    pub(super) async fn has(&self, pane: PaneId, directory: Option<&str>) -> bool {
        if !self.follows {
            return false;
        }
        let asked = (self.says)(pane.0, directory.map(str::to_owned));
        matches!(timeout(PATIENCE, asked).await, Ok(true))
    }
}

#[cfg(test)]
mod tests {
    use super::super::Checker;
    use super::*;
    use crate::guard::Call;

    const PROJECT: &str = "/home/dev/project";

    fn bash(command: &str, directory: &str) -> Call {
        Call {
            tool: "Bash",
            fields: vec![("command", command.to_owned())],
        }
        .in_directory(Some(directory))
        .at_homes(["/home/dev"])
    }

    /// A checker whose gate has this pane in auto mode, begun in
    /// [`PROJECT`].
    fn checker(in_auto: u64, follows: bool) -> Checker {
        Checker {
            auto: AutoOf {
                follows,
                says: Arc::new(move |pane, directory| {
                    let is_there = directory.is_some_and(|there| there.starts_with(PROJECT));
                    Box::pin(async move { pane == in_auto && is_there })
                }),
            },
            ..Checker::new(None)
        }
    }

    /// What the checker comes to for a pane, without the log.
    async fn verdict(checker: &Checker, call: Call, pane: u64) -> Verdict {
        let usual = checker.judge(call.clone(), None).await;
        if is_liftable(&usual) && checker.auto.has(PaneId(pane), call.directory()).await {
            checker.judge_as(call, None, true).await
        } else {
            usual
        }
    }

    /// The production change this fails for: the hook asking in a pane in
    /// auto mode about what the owner wanted to run there, or leaving
    /// anything of the hard list out, or leaving it out in another pane.
    #[tokio::test]
    async fn the_hook_follows_auto_mode_of_its_pane_and_no_further() {
        let checker = checker(3, true);
        for command in ["rm -rf build", "rm notes.txt", "ssh build@host uptime"] {
            let call = || bash(command, PROJECT);
            assert_eq!(
                verdict(&checker, call(), 3).await,
                Verdict::AUTO,
                "{command}"
            );
            let other = verdict(&checker, call(), 4).await;
            assert_eq!(other.decision, Decision::Ask, "{command}");
            // The agent went elsewhere: the gate lets nothing go there.
            let elsewhere = verdict(&checker, bash(command, "/home/dev/other"), 3).await;
            assert_eq!(elsewhere.decision, Decision::Ask, "{command}");
        }
        for command in [
            "rm -rf /",
            "rm -rf ../x",
            "cd / && rm -rf etc",
            "ssh host 'rm -rf /'",
            "sudo ls",
            "mkfs.ext4 /dev/sda1",
        ] {
            let said = verdict(&checker, bash(command, PROJECT), 3).await;
            assert_eq!(said.decision, Decision::Ask, "{command}");
        }
        let refused = verdict(&checker, bash("cat ~/.ssh/id_ed25519", PROJECT), 3).await;
        assert_eq!(refused, Verdict::deny("ssh_files"));
    }

    /// Finding M1 of the second review: until the owner says otherwise a
    /// hook asks as on the day before auto mode. The production change this
    /// fails for: the word `auto` going out while the switch is off, or the
    /// checker of the program not going by the switch.
    #[tokio::test]
    async fn switched_off_every_hook_asks_as_before() {
        let checker = checker(3, false);
        for (command, rule) in [("rm -rf build", "rm"), ("ssh build@host uptime", "remote")] {
            let said = verdict(&checker, bash(command, PROJECT), 3).await;
            assert_eq!(said, Verdict::ask(rule), "{command}");
        }
        assert_eq!(AutoOf::default().follows, HOOKS_FOLLOW_AUTO_MODE);
    }

    /// The production change this fails for: a place that does not open
    /// (every pattern in doubt) and auto mode leaving a question out.
    #[tokio::test]
    async fn where_the_patterns_are_in_doubt_nothing_is_left_out() {
        let checker = Checker {
            blind: true,
            ..checker(3, true)
        };
        let said = verdict(&checker, bash("rm -rf build", PROJECT), 3).await;
        assert_eq!(said.decision, Decision::Ask);
    }
}
