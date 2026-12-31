//! What Mimir says about what panes run in (`docs/SPEC.md`, "Laufzeit eines
//! Panes"). One language per program: the language is one for the process,
//! so each test asks for its text by name or stays with the fallback.

use mimir_proto::{PaneId, PaneRunsIn, PaneRuntime, PlainWhy, WhyNoBox};
use mimir_ui::runtime_view::{always, not_opened, reason, replaceable, RuntimeState};

/// The link the core names with the one reason that speaks of a link.
const LINK: &str = "/home/u/.local/share";

fn state(set: PaneRuntime, no_box: Option<WhyNoBox>, panes: Vec<PaneRunsIn>) -> RuntimeState {
    RuntimeState {
        set,
        no_box,
        link: Some(LINK.to_owned()),
        panes,
    }
}

/// Finding N6. Fails if the refusal for a link does not name it, or not what
/// helps against it.
#[test]
fn the_link_that_is_in_the_way_is_named_with_the_remedy() {
    let why = WhyNoBox::LinkOnTheWay;
    let on_the_page = state(PaneRuntime::Box, Some(why), Vec::new()).holds();
    for said in [on_the_page, not_opened(why, Some(LINK))] {
        for word in [LINK, "XDG_DATA_HOME", "XDG_CONFIG_HOME"] {
            assert!(said.contains(word), "{word}: {said}");
        }
    }
}

/// Fails if a box that cannot be made is said to be there, or if the reason
/// is left out.
#[test]
fn a_box_that_cannot_be_made_is_never_said_to_hold() {
    let holds = state(PaneRuntime::Box, None, Vec::new()).holds();
    for why in WhyNoBox::ALL {
        let cannot = state(PaneRuntime::Box, Some(why), Vec::new());
        assert_ne!(cannot.holds(), holds);
        assert!(cannot.holds().contains(&reason(why, Some(LINK))), "{why:?}");
        // Panes open without one only for the machine's own reasons, and
        // only then does the page say that they do.
        assert_eq!(cannot.holds().contains("tmux"), why.is_machines());
        assert!(!cannot.can_box());
    }
}

/// Finding N9. Fails if the notice says of the machine what is no word of the
/// machine's (the page says the opposite beside it), or leaves the reason out.
#[test]
fn the_notice_blames_the_machine_only_for_its_own_reasons() {
    let machine = mimir_ui::text("notice.no_box", "en");
    let failed = mimir_ui::text("notice.box_failed", "en");
    let begins = |text: &str| text.split("%{").next().unwrap_or_default().to_owned();
    assert_ne!(begins(&machine), begins(&failed));
    for why in WhyNoBox::ALL {
        let said = not_opened(why, Some(LINK));
        assert!(said.contains(&reason(why, Some(LINK))), "{why:?}");
        let expected = if why.is_machines() { &machine } else { &failed };
        assert!(said.starts_with(&begins(expected)), "{why:?}: {said}");
    }
}

/// Finding N4. Fails if the text for a program that was replaced sends the user
/// to the start of a new one before the older panes, which can still replace
/// it, are closed.
#[test]
fn after_an_update_the_older_panes_are_closed_first() {
    for (locale, close, start) in [
        ("de", "älteren Panes", "starte dann Mimir neu"),
        ("en", "older panes first", "start Mimir again"),
    ] {
        let said = mimir_ui::text("runtime.why_program_replaced", locale);
        let at = |words: &str| {
            said.find(words)
                .unwrap_or_else(|| panic!("{locale}: {said}"))
        };
        assert!(at(close) < at(start), "{locale}: {said}");
    }
}

/// Finding N8. A core that is given no boxes opens panes without one, which is
/// for tests. Fails if the program gives none in some case: a `None`, a `map`
/// or an `if` around the one line that hands them over.
#[test]
fn the_program_always_gives_the_core_its_boxes() {
    use mimir_testkit::sources::{production_sources, AtLeast};
    let floor = AtLeast {
        files: 20,
        bytes: 100_000,
    };
    let sources = production_sources(&["mimir-ui"], floor);
    let given: Vec<String> = sources
        .iter()
        .flat_map(|source| source.lines().map(move |(_, line)| (&source.name, line)))
        .filter(|(_, line)| line.contains("core_options.boxes"))
        .map(|(name, line)| format!("{name}: {line}"))
        .collect();
    assert_eq!(
        given,
        ["mimir-ui/src/main.rs: core_options.boxes = Some(Arc::new(boxes));"]
    );
}

/// Fails if a program that can be replaced is not named, or if nothing is
/// said where there is none. Finding N2: and if of one that a program in a box
/// can replace as well only the half is said.
#[test]
fn the_programs_mimir_starts_are_named_where_they_can_be_replaced() {
    let mimir = std::path::PathBuf::from("/home/u/.local/bin/mimir");
    let tmux = std::path::PathBuf::from("/home/u/brew/bin/tmux");
    let said = replaceable(std::slice::from_ref(&mimir), &[]);
    assert!(said.contains("/home/u/.local/bin/mimir") && said.contains("/usr/local"));
    assert_ne!(replaceable(&[], &[]), said);
    assert!(!replaceable(&[], &[]).is_empty());
    let both = replaceable(&[mimir, tmux.clone()], &[tmux]);
    assert_eq!(both.matches("/home/u/brew/bin/tmux").count(), 2, "{both}");
    assert_eq!(
        both.matches("/home/u/.local/bin/mimir").count(),
        1,
        "{both}"
    );
}

/// Fails if a pane without a box is left out of the list, listed without its
/// reason, or if a boxed one is listed.
#[test]
fn every_pane_without_a_box_is_named_with_why() {
    let panes = vec![
        PaneRunsIn::boxed(PaneId(1)),
        PaneRunsIn::plain(PaneId(22), PlainWhy::Chosen),
        PaneRunsIn::plain(PaneId(33), PlainWhy::NoBox(WhyNoBox::Host)),
        PaneRunsIn::plain(PaneId(44), PlainWhy::StartedSo),
        PaneRunsIn::plain(PaneId(55), PlainWhy::NotKnown),
    ];
    let said = state(PaneRuntime::Box, None, panes).without_box();
    assert_eq!(said.len(), 4);
    for (line, pane) in said.iter().zip(["22", "33", "44", "55"]) {
        assert!(line.contains(pane), "{line}");
    }
    assert!(said[1].contains(&reason(WhyNoBox::Host, None)));
    let mut different = said.clone();
    different.dedup();
    assert_eq!(different.len(), said.len());
    let none = state(PaneRuntime::Box, None, vec![PaneRunsIn::boxed(PaneId(1))]);
    assert_eq!(
        none.without_box().len(),
        1,
        "that there is none is said too"
    );
}

/// Fails if one of the texts promises more than a box holds, or if what it
/// does not hold or what stops working in it is no longer said.
#[test]
fn the_texts_stay_corrected() {
    let absolutes = [
        "niemals",
        "nie ",
        "unerreichbar",
        "kein programm",
        "vollständig",
        "never",
        "unreachable",
        "no program can",
        "nothing reaches",
        "completely",
    ];
    for locale in ["de", "en"] {
        for key in [
            "runtime.new_box",
            "runtime.new_plain",
            "runtime.new_cannot",
            "runtime.not_held",
            "ai.rule_isolation_beside",
            "ai.pane_isolated",
            "tag.isolated_about",
        ] {
            let said = mimir_ui::text(key, locale).to_lowercase();
            for absolute in absolutes {
                assert!(
                    !said.contains(absolute),
                    "{locale} {key}, {absolute}: {said}"
                );
            }
        }
        let differs = mimir_ui::text("runtime.differs", locale);
        for word in ["sudo", "ps", "kill", "systemctl --user"] {
            assert!(differs.contains(word), "{locale}, {word}");
        }
        assert!(mimir_ui::text("runtime.ends_with_it", locale).contains("nohup"));
        let not_held = mimir_ui::text("runtime.not_held", locale);
        for word in ["ssh", "~/.bashrc", "Docker", "sudo"] {
            assert!(not_held.contains(word), "{locale}, {word}");
        }
        // What the guard at the point of reach does not hold, as
        // `docs/SPEC.md` lists it, and the snapshots that are there. What the
        // search for sockets does not find is held by the guard since, and
        // is no gap any more.
        let gaps = match locale {
            "de" => [
                "anderen Rechnern",
                "Container",
                "Nameserver",
                "Schnappschüsse",
            ],
            _ => ["other machines", "container", "name servers", "snapshots"],
        };
        // Finding M3 of the review of `w-box6`: that a box can listen, and
        // for whom that is a danger.
        assert!(
            differs.contains("Port") || differs.contains("port"),
            "{locale}"
        );
        assert!(
            not_held.contains("Port") || not_held.contains("port"),
            "{locale}"
        );
        for word in ["localhost", "X11", "io_uring", "nogroup", "6.5"] {
            assert!(differs.contains(word), "{locale}, {word}");
        }
        for gap in gaps {
            assert!(not_held.contains(gap), "{locale}, {gap}");
        }
        // Isolation speaks of the box, and still names the way that is open.
        for key in ["ai.pane_isolated", "tag.isolated_about"] {
            let said = mimir_ui::text(key, locale);
            assert!(said.contains("tmux"), "{locale} {key}: {said}");
            assert!(
                said.to_lowercase().contains("box"),
                "{locale} {key}: {said}"
            );
        }
    }
    // The display only where there is one.
    assert_eq!(always(true).len(), always(false).len() + 1);
}

/// The diagnosis ("Warum die Box ab Werk noch aus ist"). Fails if a failure
/// nothing else explains is said without the step, the place and the error
/// the box named, if a place with blanks is cut, or if the snapshot that
/// leads past a box has no sentence of its own.
#[test]
fn a_failure_nothing_else_explains_names_step_place_and_error() {
    let why = WhyNoBox::Unknown;
    let bare = reason(why, None);
    let said = reason(why, Some("hide 13 /home/u/my project/x"));
    assert_ne!(said, bare);
    let denied = std::io::Error::from_raw_os_error(13).to_string();
    for word in ["hide", "/home/u/my project/x", denied.as_str()] {
        assert!(said.contains(word), "{word}: {said}");
    }
    // Without a place, and without an error of the system.
    let step_only = reason(why, Some("terminal 0"));
    assert!(
        step_only.contains("terminal") && step_only != bare,
        "{step_only}"
    );
    assert!(reason(why, Some("mounts 13")).contains(denied.as_str()));
    let placed = reason(why, Some("hide 0 /x"));
    assert!(placed.contains("/x") && !placed.contains(denied.as_str()));
    // The snapshot.
    let snapshot = reason(why, Some("snapshot 0 /home/u/.local/share/mimir-rs"));
    assert!(
        snapshot.contains("/home/u/.local/share/mimir-rs"),
        "{snapshot}"
    );
    assert!(snapshot.contains("Btrfs"), "{snapshot}");
    assert!(!snapshot.contains("snapshot 0"), "{snapshot}");
    // The search for sockets fails only where the list of the system does not
    // read: no sentence that sends the user to tidy it up.
    let unread = reason(why, Some("search 0 /proc/net/unix"));
    assert_eq!(
        unread.replace("search", "hide"),
        reason(why, Some("hide 0 /proc/net/unix"))
    );
    // What does not read says no more than before.
    assert_eq!(reason(why, Some("one-word")), bare);
    // And on the page and in the notice.
    let detail = "hide 13 /home/u/x";
    let page = RuntimeState {
        set: PaneRuntime::Box,
        no_box: Some(why),
        link: Some(detail.to_owned()),
        panes: Vec::new(),
    };
    assert!(page.holds().contains("/home/u/x"));
    assert!(not_opened(why, Some(detail)).contains("/home/u/x"));
}

/// Findings L6 and M4. Fails if the sentence in the pane leaves out the step
/// or the place, if two steps that name a place say the same, or if a name a
/// program chose steers the terminal the sentence is written to.
#[test]
fn the_sentence_in_the_pane_names_the_step_and_a_place_without_signs_that_steer() {
    use mimir_core::pane_box::{BoxStep, Refused};
    use mimir_ui::box_words::sentence;
    let said = |step: BoxStep| {
        sentence(&Refused {
            step,
            error: std::io::Error::other("why"),
            path: Some("/home/u/a\u{1b}[2J\nb".into()),
        })
    };
    let steps = [BoxStep::Hide, BoxStep::Snapshot, BoxStep::Search];
    let mut all: Vec<String> = Vec::new();
    for step in steps {
        let said = said(step);
        assert!(said.contains(step.word()), "{said}");
        assert!(said.contains("/home/u/a [2J b"), "{said:?}");
        assert!(!said.contains(char::is_control), "{said:?}");
        let without_the_word = said.replace(step.word(), "");
        assert!(!all.contains(&without_the_word), "{said}");
        all.push(without_the_word);
    }
}

/// The settings page gives each part of what holds whatever is set a name
/// of its own (30 December 2026: the section was thirty lines of prose).
/// The parts are the sentences of `always`, in its order, none more and
/// none less. Fails if a sentence is said on the page and not in `always`,
/// or the other way round.
#[test]
fn the_named_parts_are_what_always_says() {
    use mimir_ui::runtime_view::always_in_parts;

    for display in [false, true] {
        let parts = always_in_parts(display);
        let mut said = vec![parts.differs, parts.ends];
        said.extend(parts.not_held);
        assert_eq!(said, always(display), "display: {display}");
    }
    // Every part of the section has its name in both languages.
    let names = [
        "runtime.group_new",
        "runtime.group_open",
        "runtime.group_differs",
        "runtime.group_ends",
        "runtime.group_not_held",
        "runtime.group_programs",
    ];
    for locale in ["en", "de"] {
        let mut texts: Vec<String> = names
            .into_iter()
            .map(|name| mimir_ui::text(name, locale))
            .collect();
        for text in &texts {
            assert!(!text.starts_with("runtime."), "{locale}: {text}");
        }
        texts.sort();
        texts.dedup();
        assert_eq!(texts.len(), names.len(), "{locale}: {texts:?}");
    }
}

/// Finding L8. Fails if a box that ended because its guard did is said to
/// have never been made, or without the reason: its program ran, and what it
/// was doing is lost.
#[test]
fn a_box_that_ended_with_its_guard_says_so() {
    use mimir_core::pane_box::{BoxStep, Refused};
    use mimir_ui::box_words::sentence;
    let said = |step: BoxStep| {
        sentence(&Refused {
            step,
            error: std::io::Error::other("the guard broke off"),
            path: None,
        })
    };
    let (ended, not_made) = (said(BoxStep::Unguarded), said(BoxStep::Guard));
    assert!(ended.contains("the guard broke off"), "{ended}");
    assert!(not_made.contains(BoxStep::Guard.word()), "{not_made}");
    let first_words = |said: &str| {
        said.split_whitespace()
            .take(6)
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_ne!(first_words(&ended), first_words(&not_made));
}
