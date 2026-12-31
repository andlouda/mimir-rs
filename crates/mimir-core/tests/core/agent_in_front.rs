//! Which agent program sits at the terminal of a pane, asked of the core
//! over real processes (`docs/SPEC.md`, "Mit dem Programm im Pane
//! sprechen"). The agents here are other programs at a path one is installed
//! at: what is tested is what is seen, not the agent.

use mimir_proto::{AgentEvidence, AgentProgram, InFront};

use super::*;

/// The terminal as an agent leaves it while it reads keys.
pub(super) const KEYS: &str = "stty raw -echo";

/// Where the installer of Codex puts its program, below a home.
const INSTALLED: &str = ".codex/packages/standalone/releases/0.180.0/bin/codex";

/// A program under the name of an agent, in a directory of its own.
pub(super) struct Named {
    place: tempfile::TempDir,
    file: &'static str,
}

impl Named {
    /// Where the agent is installed, below the build directory: a program in
    /// a place every program may write to is never taken for an agent.
    pub(super) fn codex(from: &str) -> Self {
        Self::copied(from, Self::below_the_build(), INSTALLED)
    }

    /// The name alone, in a directory of a project.
    fn in_a_project(from: &str) -> Self {
        Self::copied(from, Self::below_the_build(), "codex")
    }

    /// Installed as the agent is, in the directory for temporary files of
    /// the system.
    fn in_scratch(from: &str) -> Self {
        Self::copied(from, tempfile::tempdir_in("/tmp").unwrap(), INSTALLED)
    }

    fn below_the_build() -> tempfile::TempDir {
        tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap()
    }

    fn copied(from: &str, place: tempfile::TempDir, file: &'static str) -> Self {
        let to = place.path().join(file);
        std::fs::create_dir_all(to.parent().unwrap()).expect("its directory");
        // Copied with its rights: it can be executed.
        std::fs::copy(from, to).expect("a copy of the program");
        Self { place, file }
    }

    pub(super) fn path(&self) -> String {
        // Without links, as the system names it.
        let place = self.place.path().canonicalize().expect("its directory");
        place.join(self.file).display().to_string()
    }

    /// A file beside the program, for what a test has it write down.
    pub(super) fn beside(&self, name: &str) -> std::path::PathBuf {
        self.place.path().join(name)
    }
}

pub(super) async fn front(core: &Core, pane: PaneId) -> InFront {
    match core.request(Request::AgentInFront { pane }).await {
        Response::AgentInFront { front } => front,
        other => panic!("no answer about the agent: {other:?}"),
    }
}

/// Asked until it is as `fits` says, or the time is up.
pub(super) async fn front_becomes(
    core: &Core,
    pane: PaneId,
    fits: impl Fn(InFront) -> bool,
) -> InFront {
    let mut last = InFront::Unknown;
    for _ in 0..100 {
        last = front(core, pane).await;
        if fits(last.clone()) {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the answer stayed {last:?}");
}

/// Never an agent, now and for a while.
async fn never_an_agent(core: &Core, pane: PaneId, what: &str) {
    for _ in 0..10 {
        let front = front(core, pane).await;
        assert!(!matches!(front, InFront::Agent(_)), "{what}: {front:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn an_agent_that_reads_keys_is_named_with_its_process_and_gone_with_it() {
    let (core, mut events) = start();
    let agent = Named::codex("/bin/sleep");
    let pane = open(&core, &format!("{KEYS}; exec {} 30", agent.path())).await;
    let found = front_becomes(&core, pane, |front| matches!(front, InFront::Agent(_))).await;
    let InFront::Agent(found) = found else {
        unreachable!("it was just looked at");
    };
    assert_eq!(found.program, AgentProgram::Codex);
    assert!(found.started > 0);
    // Proven here, and by which file, for the user to see.
    assert_eq!(found.evidence, AgentEvidence::Proof);
    assert_eq!(found.path, Some(agent.path()));
    // The same process says the same again.
    assert_eq!(front(&core, pane).await, InFront::Agent(found));

    // The same program without the keys: what is typed is a line, and
    // whoever comes next reads it.
    let lines = open(&core, &format!("exec {} 30", agent.path())).await;
    never_an_agent(&core, lines, "a terminal that reads lines").await;

    let unknown = core
        .request(Request::AgentInFront { pane: PaneId(9999) })
        .await;
    assert!(is_error(&unknown, ErrorCode::UnknownPane), "{unknown:?}");
    drop(events.try_recv());
    core.stop().await;
}

/// Findings H1 to H3 of the review of `w-auto5`. In each of these panes the
/// shell "does not wait at its prompt", and the first fix let text through.
#[tokio::test]
async fn what_is_no_agent_is_never_one_however_the_terminal_stands() {
    let (core, mut events) = start();
    for script in [
        // A program that does not read: the shell behind it will.
        "sleep 30; read line",
        "stty raw -echo; exec sleep 30",
        // A shell without a line editor, and one inside another.
        "exec sh -i",
        "sh -c 'sh -i; :'; :",
        // A question for a password.
        "stty -echo; read secret",
        // A program that only calls itself an agent.
        "stty raw -echo; exec bash -c 'exec -a codex sleep 30'",
    ] {
        let pane = open(&core, script).await;
        never_an_agent(&core, pane, script).await;
    }
    drop(events.try_recv());
    core.stop().await;
}

/// The production change this fails for: only the leader of the group being
/// looked at. The agent here is a shell under its name, which starts a
/// second program in its own group.
#[tokio::test]
async fn a_second_program_with_the_terminal_ends_the_proof_and_one_without_does_not() {
    let (core, mut events) = start();
    let agent = Named::codex("/bin/sh");
    let with = |inner: &str| format!("{KEYS}; exec {} -c '{inner}'", agent.path());

    let quiet = open(
        &core,
        &with("sleep 30 </dev/null >/dev/null 2>&1 & wait; :"),
    )
    .await;
    front_becomes(&core, quiet, |front| matches!(front, InFront::Agent(_))).await;

    let shared = open(&core, &with("sleep 30; :")).await;
    front_becomes(&core, shared, |front| front == InFront::Unknown).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    never_an_agent(&core, shared, "a child with the terminal").await;
    drop(events.try_recv());
    core.stop().await;
}

/// Finding M3 of the review of `w-auto6`. The production change this fails
/// for: taking a file for an agent by its name alone, wherever it lies.
#[tokio::test]
async fn a_program_named_like_an_agent_in_a_project_or_for_temporary_files_is_none() {
    let (core, mut events) = start();
    for copy in [
        Named::in_a_project("/bin/sleep"),
        Named::in_scratch("/bin/sleep"),
    ] {
        let pane = open(&core, &format!("{KEYS}; exec {} 30", copy.path())).await;
        never_an_agent(&core, pane, &copy.path()).await;
    }
    drop(events.try_recv());
    core.stop().await;
}

/// Finding M1 of the same review: a leader that is stopped reads nothing.
/// The production change this fails for: not looking at the state of the
/// members of the group.
#[tokio::test]
async fn an_agent_that_is_stopped_is_not_proven() {
    let (core, mut events) = start();
    let agent = Named::codex("/bin/sleep");
    // The agent is the first process, so nobody takes the terminal back.
    let pane = open(&core, &format!("{KEYS}; exec {} 30", agent.path())).await;
    let found = front_becomes(&core, pane, |front| matches!(front, InFront::Agent(_))).await;
    let InFront::Agent(found) = found else {
        unreachable!("it was just looked at");
    };
    let stop = std::process::Command::new("kill")
        .args(["-STOP", &found.process.to_string()])
        .status()
        .expect("kill runs");
    assert!(stop.success());
    front_becomes(&core, pane, |front| front == InFront::Unknown).await;
    never_an_agent(&core, pane, "a stopped agent").await;
    let _ = std::process::Command::new("kill")
        .args(["-KILL", &found.process.to_string()])
        .status();
    drop(events.try_recv());
    core.stop().await;
}

/// The agent ends and its shell is in front again: that is seen as another
/// program, not as "cannot tell", so that what was allowed for it ends.
#[tokio::test]
async fn the_shell_behind_an_agent_is_another_program() {
    let (core, mut events) = start();
    let agent = Named::codex("/bin/sleep");
    let script = format!(
        "{KEYS}; exec bash --norc --noprofile -c 'set -m; {} 2; read -r line'",
        agent.path()
    );
    let pane = open(&core, &script).await;
    front_becomes(&core, pane, |front| matches!(front, InFront::Agent(_))).await;
    front_becomes(&core, pane, |front| front == InFront::Other).await;
    drop(events.try_recv());
    core.stop().await;
}
