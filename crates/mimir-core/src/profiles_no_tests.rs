//! A save of a profile that takes something away is a "no" like those of the
//! gate, and a yes of another window seals nothing the profile does not say any
//! more (`docs/SPEC.md`, "Ein Profil zu speichern, das etwas wegnimmt"; finding
//! A1 of the review of `w-gv4`).

use std::sync::{Arc, Mutex};

use mimir_proto::control::{PaneInfo, Tool};
use mimir_proto::ssh::{
    HookMode, HostAgents, OtherKeysAnswer, SshAuth, SshJump, SshLogin, SshProfile, SshPurpose,
    SshShell,
};
use mimir_proto::{RecordLevel, Response};

use super::{only_gives, Profiles, KIND};
use crate::access::{
    Allows, Carried, Confirmation, Executor, Gate, PaneSession, Refusal, Reply, SET_ON,
};
use crate::audit::{AuditEntry, AuditError, AuditSink};
use crate::hooks_left::{HooksLeft, KnownThere};
use crate::seal::{MemorySeals, Seals};
use crate::security_log::SecurityLog;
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

type Change = fn(&mut SshProfile);

/// A profile that gives all it can.
fn gives_all() -> SshProfile {
    SshProfile {
        host: "10.0.0.5".to_owned(),
        user: "dev".to_owned(),
        agent_host: true,
        purpose: Some(SshPurpose::AgentHost),
        approval_sets: vec![REVIEW.to_owned()],
        agents: HostAgents::Autonomous,
        hooks: true,
        hooks_mode: HookMode::OnlyBar,
        clipboard_write: true,
        other_keys: Some(OtherKeysAnswer::AsConfigured),
        ..SshProfile::default()
    }
}

/// Fails if one of these is no "no", for each of them alone (a line of
/// `only_gives`), or if its way back is one.
#[test]
fn a_profile_that_gives_less_is_a_no_and_its_way_back_is_none() {
    let changes: [(&str, Change); 6] = [
        ("a set", |profile| profile.approval_sets.clear()),
        ("a server", |profile| {
            profile.purpose = Some(SshPurpose::Server);
        }),
        ("no look for agents", |profile| profile.agent_host = false),
        ("not autonomous", |profile| {
            profile.agents = HostAgents::Personal;
        }),
        ("asks at dangers", |profile| {
            profile.hooks_mode = HookMode::AskAtDangers;
        }),
        ("no clipboard", |profile| profile.clipboard_write = false),
    ];
    for (what, change) in changes {
        let before = gives_all();
        let mut after = before.clone();
        change(&mut after);
        assert!(!only_gives(&before, &after), "{what}");
        assert!(only_gives(&after, &before), "{what}: back");
    }
}

/// Fails if a change of a field nobody can call more or less passes for one
/// that only gives, in either direction (a line of `only_gives`). "Hooks check
/// as well" was the one that was missed (finding (a) of the review of
/// `w-gv4b`).
#[test]
fn a_profile_that_says_something_else_is_a_no() {
    let changes: [(&str, Change); 16] = [
        ("hooks check", |profile| profile.hooks_check = true),
        ("no hooks", |profile| profile.hooks = false),
        ("record", |profile| {
            profile.hooks_record = RecordLevel::Prompts;
        }),
        ("bar list", |profile| {
            profile.bar_set = Some("aa11aa11aa11aa11aa11aa11aa11aa11".to_owned());
        }),
        ("no kind", |profile| profile.purpose = None),
        ("host", |profile| profile.host = "10.0.0.6".to_owned()),
        ("port", |profile| profile.port = 2222),
        ("user", |profile| profile.user = "other".to_owned()),
        ("jump", |profile| profile.jumps.push(SshJump::default())),
        ("auth", |profile| profile.auth = SshAuth::Key),
        ("key path", |profile| {
            profile.key_path = "~/.ssh/other".to_owned();
        }),
        ("login", |profile| {
            profile.login = SshLogin::HardwareKey {
                key: "bb11bb11bb11bb11bb11bb11bb11bb11".to_owned(),
            };
        }),
        ("secret source", |profile| {
            profile.secret_source = Some("elsewhere".to_owned());
        }),
        ("other keys", |profile| {
            profile.other_keys = Some(OtherKeysAnswer::OnlyChosen);
        }),
        ("shell", |profile| profile.shell = SshShell::Clean),
        ("shell settings", |profile| {
            profile.shell_settings = "~/.profile".to_owned();
        }),
    ];
    for (what, change) in changes {
        let before = gives_all();
        let mut after = before.clone();
        change(&mut after);
        assert!(!only_gives(&before, &after), "{what}");
        assert!(!only_gives(&after, &before), "{what}: back");
    }
}

/// Fails if a save that touches no right voids a yes in every window.
#[test]
fn another_name_is_no_no() {
    let changes: [(&str, Change); 5] = [
        ("nothing", |_| {}),
        ("name", |profile| profile.name = "Other".to_owned()),
        ("tmux", |profile| profile.tmux = !profile.tmux),
        ("layout", |profile| profile.layout_on_host = true),
        ("declined", |profile| profile.hooks_declined = true),
    ];
    for (what, change) in changes {
        let mut after = gives_all();
        change(&mut after);
        assert!(only_gives(&gives_all(), &after), "{what}");
    }
}

/// The hook of the host begins to check while a yes waits in another window.
/// Fails if the save leaves no mark (`Profiles::store_checked`).
#[test]
fn a_yes_of_before_the_hooks_checked_is_void() {
    for vault in [true, false] {
        let setup = Setup::new(vault);
        let gate = setup.window(&Arc::default());
        let checks = SshProfile {
            hooks: true,
            hooks_check: true,
            ..setup.profile.clone()
        };
        let yes = gate.clicked();
        save(&setup.profiles, &checks, &setup.profile);
        let host = Allows::Host("checks.example".to_owned());
        assert!(!gate.add_rule_at(yes, &host), "vault {vault}");
        assert!(gate.add_rule_at(gate.clicked(), &host), "vault {vault}");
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
        let nothing_stays = HooksLeft::of(KnownThere::Nothing, None, &SecurityLog::default());
        let deleted = profiles.delete(&with.id, &nothing_stays);
        assert!(matches!(deleted, Response::Done));
        assert!(!gate.add_rule_at(yes, &rule("gone")), "vault {vault}");
        assert_eq!(gate.rules().len(), 1, "vault {vault}");
    }
}
