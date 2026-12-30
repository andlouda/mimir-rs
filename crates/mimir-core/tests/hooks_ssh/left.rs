//! What the log says when a profile is deleted and Mimir's hooks stay on its
//! host, against the host of the tests (`docs/SPEC.md`, "Hooks ausschalten,
//! Profil löschen"). The table of all cases, without a host, is in
//! `src/hooks_left_tests.rs`.

use super::*;

const LEFT: &str = "hooks_host_left";
const OFF: &str = "hooks_host_recommended_off";

impl Setup {
    /// What the user's side did, with how it came out, the clearing beside
    /// the file left out.
    fn said(&self) -> Vec<(String, ReadOutcome)> {
        self.hook_log()
            .into_iter()
            .filter(|entry| entry.role == "user" && entry.tool != "hooks_host_cleared")
            .map(|entry| (entry.tool, entry.outcome))
            .collect()
    }

    async fn delete(&self, profile: &SshProfile) {
        let id = profile.id.clone();
        let deleted = self.request(Request::DeleteProfile { id }).await;
        assert_eq!(deleted, Response::Done);
    }

    /// Ends the core and starts another on the same data: it has reached no
    /// host yet.
    async fn next_run(self) -> Self {
        let Self { server, core, .. } = self;
        timeout(PATIENCE, core.stop()).await.expect("stops");
        let socket = server.path("run").join("next.sock");
        let audit = server.path("audit");
        let (core, events) = Core::start(CoreOptions {
            shell: "/bin/sh".into(),
            data: Some(server.path("data")),
            ssh: Some(server.client()),
            hooks: Some(HookListener::bind(&socket, &audit).expect("a socket for hooks")),
            ..CoreOptions::default()
        });
        Self {
            server,
            core,
            events,
        }
    }
}

fn set_up_and(more: &[(&str, ReadOutcome)]) -> Vec<(String, ReadOutcome)> {
    let first = ("hooks_host_recommended_on", ReadOutcome::Done);
    std::iter::once(&first)
        .chain(more)
        .map(|(tool, outcome)| ((*tool).to_owned(), outcome.clone()))
        .collect()
}

/// Reached, and removed before: the removal stands in the log, and nothing is
/// said to stay. Fails if the deletion goes by the switch of the profile or by
/// an earlier reading.
#[tokio::test]
async fn after_a_removal_nothing_is_said_to_stay() {
    if !has_sender() {
        return;
    }
    let Some(mut setup) = Setup::start(false) else {
        return;
    };
    let profile = setup.store("plain", false, false).await;
    setup.open(&profile).await;
    setup.set_up(&profile).await;
    let plan = setup.plan(&profile, HostHooksChange::Remove).await;
    assert_eq!(setup.apply(&plan).await, Response::Done);
    setup.delete(&profile).await;
    assert_eq!(setup.said(), set_up_and(&[(OFF, ReadOutcome::Done)]));
    timeout(PATIENCE, setup.core.stop()).await.expect("stops");
}

/// Reached, and a removal was refused: it has its second entry, and the
/// deletion says that the hooks stay. Fails if a removal that failed counts as
/// one that was made.
#[tokio::test]
async fn after_a_removal_that_failed_the_hooks_are_said_to_stay() {
    if !has_sender() {
        return;
    }
    let Some(mut setup) = Setup::start(false) else {
        return;
    };
    let profile = setup.store("plain", false, false).await;
    setup.open(&profile).await;
    setup.set_up(&profile).await;
    let plan = setup.plan(&profile, HostHooksChange::Remove).await;
    // Changed between the plan and the yes: not written.
    let file = setup.server.home().join(".claude/settings.json");
    let mut bytes = std::fs::read(&file).unwrap();
    bytes.push(b'\n');
    std::fs::write(&file, &bytes).unwrap();
    let refused = setup.apply(&plan).await;
    assert!(matches!(refused, Response::Error { .. }), "{refused:?}");
    setup.delete(&profile).await;
    let failed = ReadOutcome::Refused("busy".to_owned());
    assert_eq!(
        setup.said(),
        set_up_and(&[
            (OFF, ReadOutcome::Done),
            (OFF, failed),
            (LEFT, ReadOutcome::Done)
        ])
    );
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    timeout(PATIENCE, setup.core.stop()).await.expect("stops");
}

/// Not reached in this run. Fails if only a host of this run is asked, as
/// before.
#[tokio::test]
async fn a_host_that_was_not_reached_in_this_run_is_said_to_keep_the_hooks() {
    if !has_sender() {
        return;
    }
    let Some(mut setup) = Setup::start(false) else {
        return;
    };
    let profile = setup.store("plain", false, false).await;
    setup.open(&profile).await;
    setup.set_up(&profile).await;
    let setup = setup.next_run().await;
    setup.delete(&profile).await;
    assert_eq!(setup.said(), set_up_and(&[(LEFT, ReadOutcome::Done)]));
    timeout(PATIENCE, setup.core.stop()).await.expect("stops");
}

/// The switch went off first, which has its own line; the deletion says it
/// again, in the same run and in the next one, and once each. Fails if a switch
/// that is off ends the question, or if the stop and the deletion both speak.
#[tokio::test]
async fn with_the_switch_off_already_the_deletion_still_says_it() {
    if !has_sender() {
        return;
    }
    for next_run in [false, true] {
        let Some(mut setup) = Setup::start(false) else {
            return;
        };
        let profile = setup.store("plain", false, false).await;
        setup.open(&profile).await;
        setup.set_up(&profile).await;
        let Response::Profiles { profiles, .. } = setup.request(Request::ListProfiles {}).await
        else {
            panic!("no profiles");
        };
        let off = Box::new(SshProfile {
            hooks: false,
            ..profiles[0].clone()
        });
        let saved = setup.request(Request::SaveProfile { profile: off }).await;
        assert!(matches!(saved, Response::ProfileSaved { .. }), "{saved:?}");
        // This one is written beside the core.
        let first = set_up_and(&[(LEFT, ReadOutcome::Done)]);
        let waited = timeout(PATIENCE, async {
            while setup.said() != first {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        assert!(waited.is_ok(), "{:?}", setup.said());
        if next_run {
            setup = setup.next_run().await;
        }
        setup.delete(&profile).await;
        let both = set_up_and(&[(LEFT, ReadOutcome::Done), (LEFT, ReadOutcome::Done)]);
        assert_eq!(setup.said(), both, "next run: {next_run}");
        timeout(PATIENCE, setup.core.stop()).await.expect("stops");
    }
}
