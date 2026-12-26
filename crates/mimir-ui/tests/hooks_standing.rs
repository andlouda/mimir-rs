//! What the page "Hooks" says of what stands on an SSH host (findings H1,
//! M2, T5 and S3 of the audit of the hooks on hosts, 25 December 2026).
//! Words only: no window.

use mimir_proto::ssh::{HookMode, HostAgents};
use mimir_proto::{
    CheckState, HostChecking, HostFileRead, HostHooks, HostHooksForward, HostInventory,
    HostStanding, HostThing, HostThingRow, KeptRules, KeptRulesWhy, PartStanding, RecordLevel,
    StaysWhy,
};
use mimir_ui::hooks_page::standing::{
    check_note, checking_override, inventory_line, inventory_sum, kept_rules_text, part_text,
    read_text, read_text_at, reporting_override, short_word, Part,
};
use mimir_ui::hooks_page::{self, three_switches_text, HooksTag, HostView, ON_MARK};

/// A host read by the core, with every part as its profile says.
fn as_wanted() -> HostStanding {
    HostStanding {
        read: HostFileRead::Read,
        read_at: None,
        writing: false,
        switched_off: false,
        reporting: PartStanding::AsWanted,
        reporting_on: 14,
        reporting_all: 14,
        checking: PartStanding::AsWanted,
        checking_mode: Some(HookMode::AskAtDangers),
        checking_agents: Some(HostAgents::Personal),
        recording: PartStanding::AsWanted,
        recorded: Some(RecordLevel::Actions),
        deny: PartStanding::AsWanted,
        deny_rules: 16,
        deny_all: 16,
        other_version: 0,
        foreign: 0,
    }
}

fn checking(state: CheckState, standing: HostStanding) -> HostChecking {
    HostChecking {
        profile: "p".into(),
        state,
        problem: None,
        connected: true,
        checker: None,
        agents: HostAgents::Personal,
        mode: HookMode::AskAtDangers,
        entry: Default::default(),
        standing,
    }
}

fn view(label: &str, checking: Option<HostChecking>) -> HostView {
    let hooks = HostHooks {
        profile: "p".into(),
        switched_on: true,
        declined: false,
        connected: true,
        active: true,
        forward: HostHooksForward::Up,
        sender: None,
        dropped: 0,
        lines: Default::default(),
        forwards_agent: false,
    };
    let mut view = HostView::new(label.to_owned(), hooks);
    view.checking = checking;
    view.record = RecordLevel::Actions;
    view
}

/// Finding H1: every part has a sentence of its own for each way it can
/// stand against the profile, and only "as the profile says" carries the
/// mark of "on".
///
/// Guards `part_text`: with the sentence taken from the wish of the profile
/// (one text whatever the host has), the comparison of the texts fails.
#[test]
fn each_part_says_how_the_host_stands_against_the_profile() {
    for part in Part::ALL {
        let mut texts: Vec<(&str, String)> = Vec::new();
        for state in [
            PartStanding::AsWanted,
            PartStanding::WantedNotOnHost,
            PartStanding::OnHostNotWanted,
            PartStanding::Other,
            PartStanding::Unknown,
        ] {
            let mut standing = as_wanted();
            match part {
                Part::Reporting => standing.reporting = state,
                Part::Checking => standing.checking = state,
                Part::Recording => standing.recording = state,
                Part::Deny => standing.deny = state,
            }
            texts.push(part_text(part, &standing));
        }
        assert_eq!(texts[0].0, ON_MARK, "{part:?}");
        for (place, (mark, text)) in texts.iter().enumerate().skip(1) {
            assert_ne!(*mark, ON_MARK, "{part:?}: {text}");
            assert!(
                texts[..place].iter().all(|(_, other)| other != text),
                "{part:?}: {text}"
            );
        }
    }
    // A file that was not read, or cannot be, never reads as "read".
    let read = read_text(&as_wanted(), true);
    assert_eq!(read.0, ON_MARK);
    for standing in [
        HostStanding::default(),
        HostStanding {
            read: HostFileRead::CannotBeRead,
            ..HostStanding::default()
        },
        HostStanding {
            writing: true,
            ..as_wanted()
        },
    ] {
        let said = read_text(&standing, true);
        assert_ne!(said.0, ON_MARK, "{}", said.1);
        assert_ne!(said.1, read.1);
    }
    // Without a connection what was read is "as last read".
    assert_ne!(read_text(&as_wanted(), false), read);
}

/// Scenario 4 of finding H1: the switch is off and the entry still stands
/// on the host. The row said "off"; the hook runs at every call.
///
/// Guards `checking_override` in `host_checking_text` and the words of the
/// row "In short": without them both say "off".
#[test]
fn checking_that_stands_on_the_host_although_switched_off_is_not_off() {
    let off = hooks_page::host_checking_text(&checking(CheckState::Off, HostStanding::default()));
    let mut standing = as_wanted();
    standing.checking = PartStanding::OnHostNotWanted;
    let there = checking(CheckState::Off, standing.clone());
    let said = hooks_page::host_checking_text(&there);
    assert_ne!(said.1, off.1);
    assert_ne!(said.0, ON_MARK);
    assert_eq!(checking_override(&there), Some(said));
    // Switched on, forwarded, and no entry on the host: not "on".
    let mut missing = as_wanted();
    missing.checking = PartStanding::WantedNotOnHost;
    let on = hooks_page::host_checking_text(&checking(CheckState::On, as_wanted()));
    let not_set_up = hooks_page::host_checking_text(&checking(CheckState::On, missing.clone()));
    assert_eq!(on.0, ON_MARK);
    assert_ne!(not_set_up.0, ON_MARK);
    assert_ne!(not_set_up.1, on.1);
    // "In short" names the part that differs, and nothing else changes.
    let agreed = three_switches_text(&view("vm", Some(checking(CheckState::On, as_wanted()))));
    let differs = three_switches_text(&view("vm", Some(checking(CheckState::On, missing))));
    assert_ne!(agreed, differs);
    assert!(differs.contains(&short_word(PartStanding::WantedNotOnHost).unwrap()));
    assert_eq!(short_word(PartStanding::AsWanted), None);
    assert_eq!(short_word(PartStanding::Unknown), None);
    // A host the core read nothing on does not say what a host that was
    // read says (finding HT-M1; until then it said the same).
    let unread = view(
        "vm",
        Some(checking(CheckState::On, HostStanding::default())),
    );
    assert_ne!(three_switches_text(&unread), agreed);
}

/// Finding HT-M1 of the review of 25 December 2026: where the core answers
/// "not read" or "cannot be read", no surface says "on" or "off" from the
/// switches. The scenario: an agent replaces the settings file with
/// something Mimir does not take; switches on, socket forwarded.
///
/// Guards `checking_override`, `reporting_override`, `short_said` and
/// `HooksTag::of_standing`, one assertion per surface: with the words taken
/// from the switches where the standing is unknown (as before), each
/// `assert_ne!` against the words of a host that was read fails.
#[test]
fn a_file_that_cannot_be_read_is_on_nowhere() {
    let read = view("vm", Some(checking(CheckState::On, as_wanted())));
    let on_checking = hooks_page::host_checking_text(read.checking.as_ref().unwrap());
    let on_short = three_switches_text(&read);
    assert_eq!(on_checking.0, ON_MARK);
    assert_eq!(
        HooksTag::of_standing(&read.hooks, &as_wanted()),
        HooksTag::On
    );
    assert_eq!(reporting_override(&as_wanted(), true), None);
    let on_word = mimir_ui::text("hooks.three_on", "en");
    assert!(on_short.contains(&on_word));
    for standing in [
        HostStanding {
            read: HostFileRead::CannotBeRead,
            ..HostStanding::default()
        },
        HostStanding::default(),
    ] {
        let unread = view("vm", Some(checking(CheckState::On, standing.clone())));
        // The row "Checking".
        let said = hooks_page::host_checking_text(unread.checking.as_ref().unwrap());
        assert_ne!(said.0, ON_MARK, "{}", said.1);
        assert_ne!(said.1, on_checking.1);
        // The row "Hooks".
        let hooks_row = reporting_override(&standing, true).expect("a sentence of its own");
        assert_ne!(hooks_row.0, ON_MARK, "{}", hooks_row.1);
        // The row "In short": none of its three parts is "on".
        let short = three_switches_text(&unread);
        assert_ne!(short, on_short);
        assert!(!short.contains(&format!(": {on_word}")), "{short}");
        // The tag of the sidebar, the overview and the test interface.
        assert_eq!(
            HooksTag::of_standing(&unread.hooks, &standing),
            HooksTag::NotKnown
        );
        assert_ne!(HooksTag::NotKnown.text(), HooksTag::On.text());
        // Each part says "not known" where it says anything.
        for part in Part::ALL {
            assert_ne!(part_text(part, &standing).0, ON_MARK);
        }
        // The same with the switch off: not "off" as a fact of the host.
        let off = hooks_page::host_checking_text(&checking(CheckState::Off, standing.clone()));
        let read_off = hooks_page::host_checking_text(&checking(CheckState::Off, {
            let mut nothing = as_wanted();
            nothing.checking_mode = None;
            nothing.checking_agents = None;
            nothing
        }));
        assert_ne!(off.1, read_off.1);
    }
    // An entry on the host that does not check as the profile says is not
    // "on" either, although the switch is on and Mimir is reached.
    let mut other = as_wanted();
    other.checking = PartStanding::Other;
    let said = hooks_page::host_checking_text(&checking(CheckState::On, other.clone()));
    assert_ne!(said.0, ON_MARK);
    assert_eq!(said, part_text(Part::Checking, &other));
    // Entries that stand on the host of another version, or only in part,
    // do not make the tag "on".
    let mut partial = as_wanted();
    partial.reporting = PartStanding::Other;
    assert_ne!(HooksTag::of_standing(&read.hooks, &partial), HooksTag::On);
    // A reading that is old says how old, and is no tick any more.
    let mut old = as_wanted();
    old.read_at = Some(1_000_000);
    let fresh = read_text_at(&old, true, Some(1_000_000 + 60_000));
    let stale = read_text_at(&old, true, Some(1_000_000 + 10 * 60_000));
    assert_eq!(fresh.0, ON_MARK);
    assert_ne!(stale.0, ON_MARK);
    assert!(
        stale.1.starts_with(&fresh.1) && stale.1.contains("10"),
        "{}",
        stale.1
    );
    assert_eq!(read_text_at(&old, true, None), fresh);
}

/// Finding M2: the plan of a removal says of each thing whether it goes or
/// stays, and why; and M1: which rules stay.
///
/// Guards `inventory_line`, `inventory_sum` and `kept_rules_text`.
#[test]
fn a_removal_says_what_goes_and_what_stays_and_why() {
    let row = |thing, name: Option<&str>, stays| HostThingRow {
        thing,
        count: 1,
        name: name.map(str::to_owned),
        stays,
    };
    let goes = inventory_line(&row(HostThing::OtherSocket, Some("hook-a.sock"), None));
    let stays = inventory_line(&row(
        HostThing::OtherSocket,
        Some("hook-a.sock"),
        Some(StaysWhy::SomebodyListens),
    ));
    assert_ne!(goes, stays);
    assert!(goes.1.contains("hook-a.sock"));
    assert!(stays.1.contains("hook-a.sock"));
    // Every reason has words of its own.
    let reasons = [
        StaysWhy::YoursBefore,
        StaysWhy::NotKnownWhose,
        StaysWhy::SomebodyListens,
        StaysWhy::CannotAsk,
        StaysWhy::NotMimirs,
        StaysWhy::NotEmpty,
        StaysWhy::Link,
        StaysWhy::DiffersFromFile,
        StaysWhy::RunningWork,
        StaysWhy::GoesLater,
    ];
    let lines: Vec<String> = reasons
        .into_iter()
        .map(|why| inventory_line(&row(HostThing::Backup, None, Some(why))).1)
        .collect();
    for (place, line) in lines.iter().enumerate() {
        assert!(lines[..place].iter().all(|other| other != line), "{line}");
    }
    let clean = HostInventory {
        rows: vec![row(HostThing::OwnSocket, Some("hook-a.sock"), None)],
        more: false,
    };
    let left = HostInventory {
        rows: vec![row(HostThing::Sessions, None, Some(StaysWhy::RunningWork))],
        more: false,
    };
    assert_ne!(inventory_sum(&clean), inventory_sum(&left));
    let rules = vec!["Read(~/.ssh/**)".to_owned()];
    let yours = kept_rules_text(&KeptRules {
        rules: rules.clone(),
        why: KeptRulesWhy::YoursBefore,
    });
    let unknown = kept_rules_text(&KeptRules {
        rules,
        why: KeptRulesWhy::NotKnown,
    });
    assert_ne!(yours, unknown);
    assert!(yours.contains("Read(~/.ssh/**)"));
}

/// Finding T5: the note in the rail said for every host that Claude Code
/// asks while Mimir is away and that the hook asks about rm. An autonomous
/// host is asked nothing, and a host that only bars is not asked about rm.
/// Finding S3: the note says that the effect has not been tried.
///
/// Guards `check_note` and its use for the note of the page: with the
/// fixed text for every host, the notes of the three pages below are one
/// and the same.
#[test]
fn the_note_about_checking_is_built_from_the_hosts_shown() {
    let host = |label: &str, mode, agents| {
        let mut standing = as_wanted();
        standing.checking_mode = Some(mode);
        standing.checking_agents = Some(agents);
        view(label, Some(checking(CheckState::On, standing)))
    };
    let personal = check_note(&[host(
        "laptop-vm",
        HookMode::AskAtDangers,
        HostAgents::Personal,
    )]);
    let autonomous = check_note(&[host("night-run", HookMode::OnlyBar, HostAgents::Autonomous)]);
    let none = check_note(&[]);
    assert_ne!(personal, autonomous);
    assert_ne!(personal, none);
    assert_ne!(autonomous, none);
    assert!(personal.contains("laptop-vm"));
    assert!(autonomous.contains("night-run"));
    // Each sentence names only the hosts it holds for.
    let both = check_note(&[
        host("laptop-vm", HookMode::AskAtDangers, HostAgents::Personal),
        host("night-run", HookMode::OnlyBar, HostAgents::Autonomous),
    ]);
    for (key, here, not_here) in [
        ("hooks.note_check_ask", "laptop-vm", "night-run"),
        ("hooks.note_check_personal", "laptop-vm", "night-run"),
        ("hooks.note_check_only_bar", "night-run", "laptop-vm"),
        ("hooks.note_check_autonomous", "night-run", "laptop-vm"),
    ] {
        let sentence = mimir_ui::text(key, "en").replace("%{hosts}", here);
        assert!(both.contains(&sentence), "{key}: {both}");
        assert!(!sentence.contains(not_here));
    }
    // What the profile says of a host that was not read is marked as that.
    let unread = view(
        "laptop-vm",
        Some(checking(CheckState::On, HostStanding::default())),
    );
    let said = check_note(&[unread]);
    assert_ne!(said, personal);
    assert!(said.contains("laptop-vm"));
    // A host that does not check is in no sentence.
    let off = view(
        "quiet",
        Some(checking(CheckState::Off, HostStanding::default())),
    );
    assert_eq!(check_note(&[off]), none);
    // Every note ends with the sentence that the effect is not yet tried,
    // in both languages (finding S3); it goes only with the probe.
    for note in [&personal, &autonomous, &none] {
        assert!(note.ends_with(&mimir_ui::text("hooks.note_check_untried", "en")));
    }
    assert!(mimir_ui::text("hooks.note_check_untried", "en").contains("not been tried"));
    assert!(mimir_ui::text("hooks.note_check_untried", "de").contains("noch nicht"));
    // The old sentences that held for no autonomous host are gone.
    for locale in ["en", "de"] {
        let base = mimir_ui::text("hooks.note_check", locale);
        assert!(!base.contains("Claude Code asks you"), "{base}");
        assert!(!base.contains("fragt Claude Code dich"), "{base}");
        let what = mimir_ui::text("hooks.note_what", locale);
        assert!(!what.contains("Mimir's hook only observes"), "{what}");
        assert!(!what.contains("Mimirs Hook beobachtet nur"), "{what}");
    }
}

/// The sentence of the profile form said "Off, the host stays free of
/// Mimir", which is untrue once a setup ran (finding M2).
#[test]
fn the_help_of_the_switch_says_that_a_setup_stays_until_it_is_removed() {
    let english = mimir_ui::text("ssh.hooks_help", "en");
    assert!(!english.contains("stays free of Mimir"), "{english}");
    assert!(english.contains("stays until you use"), "{english}");
    let german = mimir_ui::text("ssh.hooks_help", "de");
    assert!(!german.contains("frei von Mimir"), "{german}");
    assert!(german.contains("bleibt, bis du"), "{german}");
}

/// Finding M3 of the review of 26 December 2026. Fails if a part whose
/// hooks the file switches off has a tick, or the words of one that runs.
#[test]
fn a_part_the_file_switches_off_is_on_nowhere() {
    let mut off = as_wanted();
    off.switched_off = true;
    off.reporting = PartStanding::SwitchedOff;
    off.checking = PartStanding::SwitchedOff;
    off.recording = PartStanding::SwitchedOff;
    for part in [Part::Reporting, Part::Checking, Part::Recording] {
        let (mark, said) = part_text(part, &off);
        assert_ne!(mark, ON_MARK);
        assert_ne!(said, part_text(part, &as_wanted()).1);
        assert!(said.contains("disableAllHooks"), "{said}");
    }
    assert!(short_word(PartStanding::SwitchedOff).is_some());
    assert!(reporting_override(&off, true).is_some());
    let (mark, _) = hooks_page::host_checking_text(&checking(CheckState::On, off.clone()));
    assert_ne!(mark, ON_MARK);
    assert_ne!(
        HooksTag::of_standing(&view("vm", None).hooks, &off),
        HooksTag::On
    );
}
