//! Panes on SSH hosts are asked about only where the profile says so.

use super::*;

// Panes on SSH hosts. The questions of a round go to a host only if the
// profile of that host asks for it. No host is contacted here: a program
// of the test stands in the place of `ssh`.

/// What stands in the place of `ssh`: it writes a line for each call into
/// a file beside itself and ends the way `ssh` does without a connection.
/// While a file `ssh.silent` is beside it, it says nothing for a long
/// while instead, as `ssh` does over a connection that went dead; it is
/// the sleeping program itself then, so that it ends when the core lets
/// go of it.
const NO_SSH: &str = r#"#!/bin/sh
echo called >> "$0.calls"
if [ -e "$0.silent" ]; then exec sleep 120; fi
exit 255
"#;

/// A program in the place of `ssh` that reaches no host.
struct NoSsh {
    directory: tempfile::TempDir,
}

impl NoSsh {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let program = directory.path().join("ssh");
        std::fs::write(&program, NO_SSH).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        Self { directory }
    }

    fn path(&self, name: &str) -> std::path::PathBuf {
        self.directory.path().join(name)
    }

    /// An ssh client that is this program and reads nothing of the user's.
    fn client(&self) -> SshClient {
        SshClient {
            program: self.path("ssh"),
            config: Some("/dev/null".into()),
            known_hosts: Some(self.path("known_hosts")),
            own_known_hosts: None,
            agent: false,
            control_directory: self.path("control"),
        }
    }

    /// How often the program was called so far, for whatever.
    fn calls(&self) -> usize {
        std::fs::read_to_string(self.path("ssh.calls"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    /// From now on the program says nothing when it is called, or ends at
    /// once again.
    fn silent(&self, silent: bool) {
        if silent {
            std::fs::write(self.path("ssh.silent"), b"").unwrap();
        } else {
            std::fs::remove_file(self.path("ssh.silent")).unwrap();
        }
    }
}

/// A core on the host of a test that keeps its data in `data` and reaches
/// "hosts" with the program of the test.
fn core_with_hosts(
    host: &Arc<Scripted>,
    ssh: &NoSsh,
    data: &Path,
    options: CoreOptions,
) -> (Core, tokio::sync::mpsc::Receiver<Event>) {
    let options = CoreOptions {
        data: Some(data.to_owned()),
        ssh: Some(ssh.client()),
        ..options
    };
    Core::start_on(options, host.clone())
}

/// Stores a made-up profile whose panes get a session on their host, and
/// which asks for agents to be looked for there or does not.
async fn stored_profile(core: &Core, agent_host: bool) -> SshProfile {
    let profile = Box::new(SshProfile {
        host: "example.invalid".to_owned(),
        user: "dev".to_owned(),
        tmux: true,
        agent_host,
        purpose: Some(kind_for(agent_host)),
        ..SshProfile::default()
    });
    match core.request(Request::SaveProfile { profile }).await {
        Response::ProfileSaved { profile } => *profile,
        other => panic!("not saved: {other:?}"),
    }
}

/// The kind a new profile needs: a profile that looks for agents is an
/// agent host, one that does not a server (the core has no third kind for
/// a new profile).
fn kind_for(agent_host: bool) -> SshPurpose {
    if agent_host {
        SshPurpose::AgentHost
    } else {
        SshPurpose::Server
    }
}

/// Stores the profile again with the search for agents on or off.
async fn switched(core: &Core, profile: &SshProfile, agent_host: bool) {
    let profile = Box::new(SshProfile {
        agent_host,
        purpose: Some(kind_for(agent_host)),
        ..profile.clone()
    });
    let saved = core.request(Request::SaveProfile { profile }).await;
    assert!(matches!(saved, Response::ProfileSaved { .. }), "{saved:?}");
}

/// Opens a pane on the host of a profile and waits until its try to
/// connect has ended. From then on the program in the place of `ssh` is
/// called only when somebody asks the host something.
async fn pane_on_host(
    core: &Core,
    events: &mut tokio::sync::mpsc::Receiver<Event>,
    profile: &str,
) -> PaneId {
    let opened = core
        .request(Request::OpenSshPane {
            profile: profile.to_owned(),
            session: None,
            columns: 80,
            rows: 24,
            for_client: false,
            isolated: false,
        })
        .await;
    let Response::PaneOpened { pane } = opened else {
        panic!("no pane: {opened:?}");
    };
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::PaneExited { pane: ended, .. })) if ended == pane => return pane,
            Ok(Some(_)) => {}
            other => panic!("the pane never gave up connecting: {other:?}"),
        }
    }
}

#[tokio::test]
async fn a_pane_on_a_host_is_asked_about_only_if_its_profile_says_so() {
    let ssh = NoSsh::new();
    let data = tempfile::tempdir().unwrap();
    let host = with_an_agent();
    let (core, mut events) = core_with_hosts(&host, &ssh, data.path(), options());
    let here = pane_in(&core, "pane-1").await;

    // A profile that does not ask for agents to be looked for.
    let quiet = stored_profile(&core, false).await;
    pane_on_host(&core, &mut events, &quiet.id).await;
    let before = ssh.calls();
    assert!(before > 0, "the pane tried to connect with the program");

    // Its host is not asked: not by a command beside the session, not even
    // whether its connection stands. The agent on this machine is listed.
    assert_eq!(agents_of(&core).await, [in_proj(here, AgentState::Working)]);
    assert_eq!(ssh.calls(), before);

    // A profile that asks for it: its host is asked. It cannot answer, for
    // there is no connection and nothing here makes one. Its pane is left
    // out, and the agent on this machine is listed all the same.
    let looked_at = stored_profile(&core, true).await;
    pane_on_host(&core, &mut events, &looked_at.id).await;
    let before = ssh.calls();
    assert_eq!(agents_of(&core).await, [in_proj(here, AgentState::Working)]);
    assert!(ssh.calls() > before, "the host of the profile was asked");
    core.stop().await;
}

#[tokio::test]
async fn a_host_is_asked_no_more_once_the_user_has_switched_that_off() {
    let ssh = NoSsh::new();
    let data = tempfile::tempdir().unwrap();
    let host = with_an_agent();
    let (core, mut events) = core_with_hosts(&host, &ssh, data.path(), options());
    let profile = stored_profile(&core, true).await;
    pane_on_host(&core, &mut events, &profile.id).await;
    let before = ssh.calls();
    agents_of(&core).await;
    assert!(ssh.calls() > before, "the host of the profile was asked");

    // The user switches it off in the profile. No pane is opened after
    // that, so the core still has the host as it was made: it is asked no
    // more all the same.
    switched(&core, &profile, false).await;
    let before = ssh.calls();
    agents_of(&core).await;
    assert_eq!(ssh.calls(), before);

    // Switched on again, it holds from the next pane that is opened on the
    // host: the profile is read for that, and what it says then counts.
    switched(&core, &profile, true).await;
    agents_of(&core).await;
    assert_eq!(ssh.calls(), before);
    pane_on_host(&core, &mut events, &profile.id).await;
    let before = ssh.calls();
    agents_of(&core).await;
    assert!(ssh.calls() > before, "the host is asked again");

    // A profile that is deleted leaves no wish behind.
    let id = profile.id.clone();
    let deleted = core.request(Request::DeleteProfile { id }).await;
    assert_eq!(deleted, Response::Done);
    let before = ssh.calls();
    agents_of(&core).await;
    assert_eq!(ssh.calls(), before);
    core.stop().await;
}

#[tokio::test]
async fn a_silent_host_does_not_keep_the_agents_of_this_machine_waiting() {
    let ssh = NoSsh::new();
    let data = tempfile::tempdir().unwrap();
    let host = with_an_agent();
    let impatient = CoreOptions {
        agent_patience: Duration::from_millis(500),
        ..options()
    };
    let (core, mut events) = core_with_hosts(&host, &ssh, data.path(), impatient);
    let here = pane_in(&core, "pane-1").await;
    let profile = stored_profile(&core, true).await;
    pane_on_host(&core, &mut events, &profile.id).await;
    ssh.silent(true);
    let before = ssh.calls();

    // The host is asked and says nothing. The round waits for it as long
    // as its patience goes, not as long as the host takes, and the agent
    // on this machine is in the answer.
    let agents = timeout(PATIENCE, agents_of(&core)).await;
    let agents = agents.expect("the round does not wait for the silent host");
    assert_eq!(agents, [in_proj(here, AgentState::Working)]);
    assert!(ssh.calls() > before, "the host of the profile was asked");

    // The core ends the connections of its hosts when it stops; that is
    // not to wait for a program that says nothing either.
    ssh.silent(false);
    core.stop().await;
}
