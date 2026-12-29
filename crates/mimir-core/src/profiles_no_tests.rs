//! A save of a profile that takes something away is a "no" like those of the
//! gate, and a yes of another window seals nothing the profile does not say any
//! more (`docs/SPEC.md`, "Ein Profil zu speichern, das etwas wegnimmt"; finding
//! A1 of the review of `w-gv4`).

use std::sync::{Arc, Mutex};

use mimir_proto::control::{PaneInfo, Tool};
use mimir_proto::ssh::{SshProfile, SshPurpose};
use mimir_proto::Response;

use super::{Profiles, KIND};
use crate::access::{
    Allows, Carried, Confirmation, Executor, Gate, PaneSession, Refusal, Reply, SET_ON,
};
use crate::audit::{AuditEntry, AuditError, AuditSink};
use crate::seal::{MemorySeals, Seals};
use crate::sets::REVIEW;
use crate::store::Store;

type Step = Box<dyn FnOnce() + Send>;

/// Does the step once, when a set is about to go on.
#[derive(Default)]
struct Log(Mutex<Option<Step>>);

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        if entry.tool == SET_ON {
            let step = self.0.lock().unwrap().take();
            if let Some(step) = step {
                step();
            }
        }
        Ok(())
    }
}

/// The window is asked nothing here.
struct Window;

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn carry_out(&self, _tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { false })
    }
}

/// The window the user edits the profile in, and the data of both.
struct Setup {
    vault: bool,
    directory: tempfile::TempDir,
    place: Arc<MemorySeals>,
    profiles: Profiles,
    /// As it was saved first: with a set.
    profile: SshProfile,
}

impl Setup {
    fn new(vault: bool) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let place = if vault {
            MemorySeals::open()
        } else {
            MemorySeals::not_set_up()
        };
        let profiles = Profiles::open(Some(directory.path()));
        let seals = Seals::new(place.clone());
        if !vault {
            seals.load_held(profiles.store.as_ref().unwrap(), false);
        }
        let profiles = profiles.sealed_by(seals);
        let saved = profiles.save(&SshProfile {
            name: "Build box".to_owned(),
            host: "10.0.0.5".to_owned(),
            user: "dev".to_owned(),
            agent_host: true,
            purpose: Some(SshPurpose::AgentHost),
            approval_sets: vec![REVIEW.to_owned()],
            ..SshProfile::default()
        });
        let Response::ProfileSaved { profile } = saved else {
            panic!("{saved:?}");
        };
        Self {
            vault,
            directory,
            place,
            profiles,
            profile: *profile,
        }
    }

    /// Another window, with the session of the host in pane 1.
    fn window(&self, log: &Arc<Log>) -> Gate {
        let store = Arc::new(Store::open(self.directory.path()).unwrap());
        let place = self.place.another_window();
        if self.vault {
            place.unlock();
        }
        let seals = Seals::new(place);
        if !self.vault {
            seals.load_held(&store, false);
        }
        let gate = Gate::with_clock(Arc::new(Window), log.clone(), || 1_000_000);
        gate.use_seals(seals);
        gate.use_store(store, self.directory.path().to_owned());
        gate.set_pane_profile(1, self.profile.id.clone());
        gate.set_pane_session(
            1,
            PaneSession {
                profile: Some(self.profile.id.clone()),
                session: "mimir-work".to_owned(),
                created: 1_700_000_000,
            },
        );
        gate
    }

    fn without_the_set(&self) -> SshProfile {
        SshProfile {
            approval_sets: Vec::new(),
            ..self.profile.clone()
        }
    }
}

fn save(profiles: &Profiles, profile: &SshProfile, opened: &SshProfile) {
    let saved = profiles.save_from_window(profile, Some(opened), || None);
    assert!(matches!(saved, Response::ProfileSaved { .. }), "{saved:?}");
}

fn is_on(gate: &Gate, set: &str) -> bool {
    let sets = gate.pane_sets();
    sets.get(&1).is_some_and(|sets| sets.on.contains(set))
}

/// The set goes from the profile while a yes to another set of that session
/// waits for the log. Fails if that yes seals the set of the profile with its
/// own: with neither the mark of `Profiles::store_checked` nor the look in the
/// turn (`Given::still`).
///
/// The second half has no mark, as when the click fell between the mark and the
/// write of the profile. Fails without that look.
#[test]
fn a_set_taken_out_of_a_profile_is_not_sealed_by_a_yes_of_before() {
    for vault in [true, false] {
        for marked in [true, false] {
            let case = format!("vault {vault}, marked {marked}");
            let setup = Setup::new(vault);
            let log = Arc::new(Log::default());
            let gate = setup.window(&log);
            let own = gate.add_set(gate.clicked(), "Own").expect("a set");
            assert!(is_on(&gate, REVIEW), "{case}: by the profile");

            let (profiles, opened) = (setup.profiles.clone(), setup.profile.clone());
            let without = setup.without_the_set();
            let step: Step = Box::new(move || {
                if marked {
                    save(&profiles, &without, &opened);
                    return;
                }
                let store = profiles.store.as_ref().unwrap();
                store.put(KIND, &without.id, &without).unwrap();
                let content = serde_json::to_value(&without).unwrap();
                let seals = profiles.seals();
                assert!(seals.seal_written(KIND, &without.id, &content));
            });
            *log.0.lock().unwrap() = Some(step);
            assert!(!gate.set_pane_set_unticketed(1, &own, true), "{case}");
            assert!(log.0.lock().unwrap().is_none(), "{case}: it was saved");
            for window in [&gate, &setup.window(&Arc::default())] {
                assert!(!is_on(window, REVIEW), "{case}");
                assert!(!is_on(window, &own), "{case}");
            }

            assert!(gate.set_pane_set_unticketed(1, &own, true), "{case}");
            for window in [&gate, &setup.window(&Arc::default())] {
                assert!(!is_on(window, REVIEW), "{case}: for good");
                assert!(is_on(window, &own), "{case}: the next yes");
            }
        }
    }
}

/// Fails if a save that takes something away, or a deletion, leaves no mark
/// (`LaterNo::say` in `Profiles`), or if one that only gives leaves one.
#[test]
fn a_profile_that_gives_less_voids_every_yes_of_before_and_no_other_does() {
    for vault in [true, false] {
        let setup = Setup::new(vault);
        let gate = setup.window(&Arc::default());
        let rule = |name: &str| Allows::Host(format!("{name}.example"));
        let (profiles, with) = (&setup.profiles, &setup.profile);
        let without = setup.without_the_set();

        let yes = gate.clicked();
        save(profiles, &without, with);
        assert!(!gate.add_rule_at(yes, &rule("less")), "vault {vault}");

        let yes = gate.clicked();
        save(profiles, with, &without);
        assert!(gate.add_rule_at(yes, &rule("more")), "vault {vault}");

        let yes = gate.clicked();
        let server = SshProfile {
            purpose: Some(SshPurpose::Server),
            agent_host: false,
            ..without
        };
        save(profiles, &server, with);
        assert!(!gate.add_rule_at(yes, &rule("server")), "vault {vault}");

        let yes = gate.clicked();
        assert!(matches!(profiles.delete(&with.id), Response::Done));
        assert!(!gate.add_rule_at(yes, &rule("gone")), "vault {vault}");
        assert_eq!(gate.rules().len(), 1, "vault {vault}");
    }
}
