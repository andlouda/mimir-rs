//! What the page "Hooks" and the overview say of the checking hook of a
//! host whose entry is not the one its profile asks for (finding S4 of the
//! second review of 24 December 2026). Words only: no window.

use mimir_proto::ssh::{HookMode, HostAgents};
use mimir_proto::{
    CheckState, HostCheckEntry, HostChecking, HostFileAfter, HostFileRead, HostHooksChange,
    HostHooksPlan, HostStanding, PartStanding,
};
use mimir_ui::hooks_page::check_entry::{as_wish, entry_text, overview_state, plan_mode_text};
use mimir_ui::hooks_page::{self, mode_text, ON_MARK};

fn checking(state: CheckState, entry: HostCheckEntry) -> HostChecking {
    HostChecking {
        profile: "p".into(),
        state,
        problem: None,
        connected: true,
        checker: None,
        agents: HostAgents::Autonomous,
        mode: HookMode::OnlyBar,
        entry,
        // What the core read on the host, of which `entry` is one part:
        // the page takes its words about the host from this and from
        // nothing else (finding HT-M1 of the review of 25 December 2026;
        // until then this helper left it "not read", and the row said "on"
        // from the switch).
        standing: match (state, entry) {
            (_, HostCheckEntry::Unknown) => HostStanding::default(),
            (CheckState::Off, _) | (_, HostCheckEntry::AsProfile) => read(PartStanding::AsWanted),
            (_, HostCheckEntry::Missing) => read(PartStanding::WantedNotOnHost),
            (_, HostCheckEntry::Other) => read(PartStanding::Other),
        },
    }
}

/// A host whose file the core read, with its checking part standing so.
fn read(checking: PartStanding) -> HostStanding {
    HostStanding {
        read: HostFileRead::Read,
        checking,
        ..HostStanding::default()
    }
}

fn plan(mode: Option<HookMode>, bar_rules: Option<u32>) -> HostHooksPlan {
    HostHooksPlan {
        profile: "p".into(),
        token: "t".into(),
        change: HostHooksChange::SetUp,
        path: "/home/dev/.claude/settings.json".into(),
        socket_directory: "/home/dev/.mimir-rs".into(),
        hooks_before: None,
        hooks_after: Some("{}".into()),
        file_after: HostFileAfter::Written,
        checking: mode.is_some(),
        checking_mode: mode,
        bar_rules,
        permissions_before: None,
        permissions_after: None,
        recording: None,
        recording_impossible: false,
        kept_rules: None,
        inventory: None,
    }
}

/// The scenario of the review: the profile says "only bar", the host still
/// has the entry of the usual mode. The page said "Only bar: it denies the
/// bar list …" as a fact.
///
/// Guards `as_wish` and its use for the rows "It decides" and "Without
/// Mimir" of a host: with the wish handed through unchanged for every state
/// of the entry, the two `assert_ne!` fail.
#[test]
fn the_wish_of_the_profile_is_a_fact_only_where_the_host_says_the_same() {
    let wish = mode_text(HookMode::OnlyBar);
    assert_eq!(as_wish(HostCheckEntry::AsProfile, wish.clone()), wish);
    for entry in [
        HostCheckEntry::Unknown,
        HostCheckEntry::Missing,
        HostCheckEntry::Other,
    ] {
        let said = as_wish(entry, wish.clone());
        assert_ne!(said, wish, "{entry:?}");
        assert!(!said.starts_with(&wish), "{entry:?}: {said}");
        // The wish is still named, behind the word that it is one.
        assert!(said.ends_with(&wish), "{entry:?}: {said}");
    }
    assert_ne!(
        as_wish(HostCheckEntry::Unknown, wish.clone()),
        as_wish(HostCheckEntry::Other, wish.clone())
    );
    // The row "On the host" has a sentence of its own for each state, and
    // only the one that agrees carries the mark of "on".
    let texts: Vec<(&str, String)> = [
        HostCheckEntry::AsProfile,
        HostCheckEntry::Unknown,
        HostCheckEntry::Missing,
        HostCheckEntry::Other,
    ]
    .into_iter()
    .map(entry_text)
    .collect();
    assert_eq!(texts[0].0, ON_MARK);
    for (place, (mark, text)) in texts.iter().enumerate().skip(1) {
        assert_ne!(*mark, ON_MARK, "{text}");
        assert!(texts[..place].iter().all(|(_, other)| other != text));
    }
}

/// Guards `not_set_up_text` in `host_checking_text`: switched on, forwarded,
/// a checker there, and no entry in the file is not "on: the hook asks Mimir
/// before every checked call".
#[test]
fn checking_without_an_entry_on_the_host_is_not_on() {
    let (mark, on) =
        hooks_page::host_checking_text(&checking(CheckState::On, HostCheckEntry::AsProfile));
    assert_eq!(mark, ON_MARK);
    let (mark, said) =
        hooks_page::host_checking_text(&checking(CheckState::On, HostCheckEntry::Missing));
    assert_ne!(mark, ON_MARK);
    assert_ne!(said, on);
    // Off stays off, whatever the file holds.
    let (_, off) =
        hooks_page::host_checking_text(&checking(CheckState::Off, HostCheckEntry::Missing));
    assert_ne!(off, said);
}

/// Guards `overview_state`: the tag of a host says "only bars" as a fact
/// only where the host has that entry, and says that the host has the old
/// one where it has.
#[test]
fn the_overview_names_the_old_entry_instead_of_the_wish() {
    let state = || "Hooks on".to_owned();
    let confirmed = overview_state(state(), HostCheckEntry::AsProfile, true);
    let unread = overview_state(state(), HostCheckEntry::Unknown, true);
    let old = overview_state(state(), HostCheckEntry::Other, true);
    let missing = overview_state(state(), HostCheckEntry::Missing, true);
    assert_ne!(confirmed, unread);
    assert_ne!(confirmed, old);
    assert_ne!(unread, old);
    assert_eq!(old, missing);
    // The old entry is named whatever the profile wishes.
    assert_eq!(overview_state(state(), HostCheckEntry::Other, false), old);
    // A host in the usual mode whose entry agrees says nothing more.
    assert_eq!(
        overview_state(state(), HostCheckEntry::AsProfile, false),
        state()
    );
    assert_eq!(
        overview_state(state(), HostCheckEntry::Unknown, false),
        state()
    );
}

/// Guards `plan_mode_text` and the row "plan-mode" of the plan: the mode has
/// words of its own, and the number of rules that go into the entry is in
/// them.
#[test]
fn a_plan_names_how_the_hook_it_writes_decides() {
    assert_eq!(plan_mode_text(&plan(None, None)), None);
    let usual = plan_mode_text(&plan(Some(HookMode::AskAtDangers), None)).expect("a row");
    let only = plan_mode_text(&plan(Some(HookMode::OnlyBar), Some(31))).expect("a row");
    assert_ne!(usual, only);
    assert!(only.contains("31"), "{only}");
    assert!(only.contains("bar="), "{only}");
}

/// Both languages have every text, and say what to do.
#[test]
fn both_languages_say_that_the_host_has_the_old_entry_and_what_to_do() {
    for key in [
        "hooks.entry",
        "hooks.entry_as_profile",
        "hooks.entry_unknown",
        "hooks.entry_missing",
        "hooks.entry_other",
        "hooks.profile_says_unread",
        "hooks.profile_says_not_on_host",
        "hooks.host_checking_not_set_up",
        "hooks.host_plan_mode",
        "hooks.host_plan_mode_ask",
        "hooks.host_plan_mode_only_bar",
        "overview.host_hooks_old_entry",
        "overview.host_hooks_only_bar_unread",
    ] {
        for locale in ["de", "en"] {
            let text = mimir_ui::text(key, locale);
            assert!(
                text != key && !text.is_empty(),
                "{key} is missing in {locale}"
            );
        }
    }
    // What to do about it: on the page "Hooks" itself, and from the overview
    // the way there. An entry can differ by standing where the profile wants
    // none, and then setting up again is the wrong advice.
    for (key, english, german) in [
        ("hooks.entry_other", "set up again", "neu einrichten"),
        ("overview.host_hooks_old_entry", "see Hooks", "siehe Hooks"),
    ] {
        assert!(mimir_ui::text(key, "en").contains(english), "{key}");
        assert!(mimir_ui::text(key, "de").contains(german), "{key}");
    }
}
