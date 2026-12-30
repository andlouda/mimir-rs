//! A session on a host whose profile switches a set on: with no choice left for
//! it the profile decides again. So a choice that ends too much switches on what
//! the user has just switched off (finding B1 of the review of `w-gv4`).

use std::sync::atomic::{AtomicUsize, Ordering};

use mimir_core::access::SET_OFF;
use mimir_core::seal::PROFILE_KIND;
use mimir_core::sets::PANE_SETS_KIND;
use mimir_proto::ssh::{SshProfile, SshPurpose};

use super::by_entry::choices_on_disk;
use super::takings::set_is_on;
use super::*;

const PROFILE: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";
/// The pane that shows the session on the host.
const PANE: u64 = 2;

/// Three sets of the user's, each with a rule.
struct Sets {
    /// By the profile of the host, until the no.
    off: String,
    /// By the user's choice before.
    stays: String,
    /// By the yes.
    on: String,
}

fn show(gate: &Gate) {
    gate.set_pane_profile(PANE, PROFILE.to_owned());
    gate.set_pane_session(
        PANE,
        PaneSession {
            profile: Some(PROFILE.to_owned()),
            session: "mimir-work".to_owned(),
            created: MADE,
        },
    );
}

fn switch(set: &str, on: bool) -> UserChange {
    let set = set.to_owned();
    UserChange::PaneSet {
        pane: PANE,
        set,
        on,
    }
}

impl Two {
    /// Both windows show the session, and the user has made a choice for it:
    /// `off` and `stays`.
    fn on_a_host(vault: bool) -> (Self, Sets) {
        let (two, sets) = Self::with_a_host(vault);
        for window in [&two.one, &two.other] {
            show(window);
            assert!(set_is_on(window, PANE, &sets.off), "by the profile");
        }
        assert!(does_on(&two.one, switch(&sets.stays, true)));
        (two, sets)
    }

    /// The profile is saved as the window saves it, and no window shows the
    /// session yet.
    fn with_a_host(vault: bool) -> (Self, Sets) {
        let two = Two::new(vault);
        let set = |name, rule| {
            let set = two.one.add_set(two.one.clicked(), name).expect("a set");
            assert!(two.one.add_set_rule(&set, &words(rule)));
            set
        };
        let sets = Sets {
            off: set("Off", "git diff"),
            stays: set("Stays", "git log"),
            on: set("On", "git status"),
        };
        let profile = SshProfile {
            id: PROFILE.to_owned(),
            host: "10.0.0.5".to_owned(),
            user: "dev".to_owned(),
            purpose: Some(SshPurpose::AgentHost),
            agent_host: true,
            approval_sets: vec![sets.off.clone()],
            ..SshProfile::default()
        };
        two.store.put(PROFILE_KIND, PROFILE, &profile).unwrap();
        let seals = Seals::new(two.place.clone());
        if !vault {
            seals.load_held(&two.store, false);
        }
        let content = serde_json::to_value(&profile).unwrap();
        assert!(seals.seal_written(PROFILE_KIND, PROFILE, &content));
        for window in [&two.one, &two.other] {
            // The seal was made beside them: a click looks at the seals anew. No
            // settling, for the register it makes would hold the word as well.
            window.finish(window.begin(isolated(9)));
        }
        (two, sets)
    }

    fn is_off_everywhere(&self, set: &str, case: &str) {
        let next = self.starts_anew();
        show(&next);
        for window in [&self.one, &self.other, &next] {
            assert!(!set_is_on(window, PANE, set), "{case}");
        }
        next.settle_seals();
        assert!(!set_is_on(&next, PANE, set), "{case}: settled");
    }

    /// The other window does the no at this write of the first one's yes. How
    /// many choices stood then; 0 until that moment comes.
    fn no_among_the_choices(&self, writes: usize, no: UserChange) -> Arc<AtomicUsize> {
        let stood = Arc::new(AtomicUsize::new(0));
        let (counted, other, store) = (stood.clone(), self.other.clone(), self.store.clone());
        let step: Step = Box::new(move || {
            let listing = store.raw_list::<Value>(PANE_SETS_KIND).unwrap();
            counted.store(listing.live().count(), Ordering::SeqCst);
            other.finish(other.begin(no));
        });
        *self.at_write.lock().unwrap() = Some((writes, step));
        stood
    }
}

fn does_on(gate: &Gate, change: UserChange) -> bool {
    gate.finish(gate.begin_unticketed(change))
}

/// The other window has no turn for a moment, so something is kept beside the
/// vault: from then on every yes to a set writes there as well, between the
/// new choice and the end of the older one.
fn something_beside(two: &Two) {
    let list = two.one.add_bar_list("Mine").expect("a list");
    let held = File::open(two.directory.path()).unwrap();
    held.lock().unwrap();
    assert!(two.other.add_bar_rule(&list, &words("make clean")));
    held.unlock().unwrap();
    assert!(two.directory.path().join(BESIDE_KIND).exists());
    // The first window hears of it now: a word it finds only in the middle of
    // its yes voids that one, before it writes anything.
    let _ = two.one.pane_sets();
}

/// Window one switches a set on; at each of its writes window two switches off
/// what the profile has on. Fails if that yes ends the choice the no wrote
/// (`others` in `Gate::write_pane_sets`), if it says that its set is on where it
/// is not, or if the log does not say what went, once.
#[test]
fn a_set_that_is_switched_off_among_two_choices_stays_off() {
    for vault in [true, false] {
        let mut between = 0;
        for writes in 0..16 {
            let case = format!("vault {vault}, at write {writes}");
            let (two, sets) = Two::on_a_host(vault);
            if !vault {
                something_beside(&two);
            }
            let stood = two.no_among_the_choices(writes, switch(&sets.off, false));
            let done = does_on(&two.one, switch(&sets.on, true));
            if !two.came_at_write() {
                break;
            }
            two.is_off_everywhere(&sets.off, &case);
            assert_eq!(done, set_is_on(&two.one, PANE, &sets.on), "{case}");
            if stood.load(Ordering::SeqCst) == 2 {
                between += 1;
                // Each of the three, by the window that took them.
                assert_eq!(two.log_of_other.times_said(SET_OFF), 3, "{case}");
                assert_eq!(two.times_said(SET_OFF), 0, "{case}");
            }
            // The next yes is one, and brings nothing else back. The first may
            // be void: the window hears only with it what the others wrote since.
            let again = || does_on(&two.one, switch(&sets.on, true));
            assert!(again() || again(), "{case}");
            two.is_off_everywhere(&sets.off, &case);
        }
        assert!(between > 0, "vault {vault}: never between the two");
    }
}

/// The first window does not show the session and lifts its lower level on the
/// page "AI". While it does, the other one switches off there what the profile
/// has on: that is a choice nobody had made before. Fails if the lift ends it
/// (`ended` in `Gate::lift_kept_limit`): it ends what it read, and with that
/// choice gone the profile would decide again.
#[test]
fn a_choice_that_is_made_while_a_session_is_lifted_stays() {
    for vault in [true, false] {
        let mut came = 0;
        for writes in 0..16 {
            let case = format!("vault {vault}, at write {writes}");
            let (two, sets) = Two::with_a_host(vault);
            show(&two.other);
            let lower = UserChange::PaneLevel {
                pane: PANE,
                highest: Level::Write,
            };
            assert!(two.other.finish(two.other.begin(lower)), "{case}");
            // A click looks at the seals anew.
            two.one.finish(two.one.begin(isolated(9)));
            let listed = two.one.kept_limits();
            assert_eq!(listed.len(), 1, "{case}: {listed:?}");
            assert_eq!(listed[0].highest, Some(Level::Write), "{case}");

            let _ = two.no_among_the_choices(writes, switch(&sets.off, false));
            let _ = two.one.lift_kept_limit(two.one.clicked(), &listed[0]);
            if !two.came_at_write() {
                break;
            }
            came += 1;
            assert_eq!(two.live(PANE_SETS_KIND).len(), 1, "{case}: it stays");
            two.is_off_everywhere(&sets.off, &case);
        }
        // The mark is tried, and the entry of the level goes.
        assert!(came > 1, "vault {vault}: {came}");
    }
}

/// The same moment, and afterwards somebody puts the choice of before back in
/// the place of the one the no wrote. Without a vault only the word beside it is
/// left then. Fails if `Gate::restrict_set` keeps none because nothing is on
/// while two choices stand.
#[test]
fn a_set_that_is_switched_off_among_two_choices_is_kept_beside_them() {
    let mut between = 0;
    for writes in 0..16 {
        let case = format!("at write {writes}");
        let (two, sets) = Two::on_a_host(false);
        let before = choices_on_disk(&two);
        let stood = two.no_among_the_choices(writes, switch(&sets.off, false));
        let _ = does_on(&two.one, switch(&sets.on, true));
        if !two.came_at_write() {
            break;
        }
        if stood.load(Ordering::SeqCst) != 2 {
            continue;
        }
        between += 1;
        let choices = two.directory.path().join(PANE_SETS_KIND);
        for file in std::fs::read_dir(choices).unwrap() {
            std::fs::remove_file(file.unwrap().path()).unwrap();
        }
        for (file, bytes) in before {
            std::fs::write(file, bytes).unwrap();
        }
        two.is_off_everywhere(&sets.off, &case);
    }
    assert!(between > 0, "never between the two");
}
