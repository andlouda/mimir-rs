//! Three texts that said something else than the code does (finding S7 of
//! the second review of 24 December 2026). Words only: no window.

use mimir_proto::ssh::{HookMode, HostAgents};
use mimir_ui::hooks_page::agents_text;
use mimir_ui::hooks_page::check_entry::agents_text_in;

/// The row "Without Mimir" of a personal host said "every checked call
/// asks" in "only bar" too, where the hook says nothing about most calls.
///
/// Guards the arms for `HookMode::OnlyBar` in `agents_text_in` and its use
/// for the row: with `agents_text(agents)` for every mode, the first
/// assertion fails.
#[test]
fn without_mimir_a_personal_host_in_only_bar_is_not_said_to_ask_about_every_call() {
    for agents in [HostAgents::Personal, HostAgents::Autonomous] {
        assert_eq!(
            agents_text_in(agents, HookMode::AskAtDangers),
            agents_text(agents)
        );
        assert_ne!(
            agents_text_in(agents, HookMode::OnlyBar),
            agents_text(agents)
        );
    }
    assert_ne!(
        agents_text_in(HostAgents::Personal, HookMode::OnlyBar),
        agents_text_in(HostAgents::Autonomous, HookMode::OnlyBar)
    );
    // What holds while no Mimir is connected, and that an agent outside a
    // pane is asked while one is: the two were one case in the text of
    // before, and the second was wrong.
    for (locale, words) in [
        (
            "en",
            [
                "while no Mimir is connected to the host",
                "Claude Code's own rules decide the rest",
                "outside a pane is asked about every other checked call",
            ],
        ),
        (
            "de",
            [
                "Solange kein Mimir mit dem Host verbunden ist",
                "Den Rest entscheiden Claude Codes eigene Regeln",
                "Außerhalb eines Panes fragt jeder andere geprüfte Aufruf",
            ],
        ),
    ] {
        for key in [
            "hooks.agents_personal_only_bar",
            "hooks.agents_autonomous_only_bar",
        ] {
            let text = mimir_ui::text(key, locale);
            for word in words {
                assert!(text.contains(word), "{locale} {key}, {word}: {text}");
            }
        }
    }
}

/// The help of "only bar" said "about everything else it says nothing"; it
/// asks and denies more than the list, and the text names each case, the
/// program that cannot be read among them.
///
/// Guards the text `ssh.hooks_only_bar_help` in both locale files.
#[test]
fn the_help_of_only_bar_names_what_the_hook_asks_and_denies_beside_the_list() {
    for (locale, words) in [
        (
            "en",
            [
                "program_unreadable",
                "too long",
                "20 checks a second",
                "seal of the profile",
                "autonomous",
            ],
        ),
        (
            "de",
            [
                "program_unreadable",
                "zu lang",
                "20 Prüfungen je Sekunde",
                "Siegel des Profils",
                "autonomen",
            ],
        ),
    ] {
        let help = mimir_ui::text("ssh.hooks_only_bar_help", locale);
        for word in words {
            assert!(help.contains(word), "{locale}: {word} is not in: {help}");
        }
    }
}

/// A set was said to hold "only in the panes where you switch it on"; the
/// switch of a profile puts "Review" on in every pane of its host.
///
/// Guards the text `ai.sets_what` in both locale files.
#[test]
fn a_set_is_said_to_hold_where_a_profile_switches_it_on_as_well() {
    let english = mimir_ui::text("ai.sets_what", "en");
    assert!(!english.contains("holds only in the panes"), "{english}");
    assert!(
        english.contains("every pane of a host whose profile"),
        "{english}"
    );
    let german = mimir_ui::text("ai.sets_what", "de");
    assert!(!german.contains("gilt nur in den Panes"), "{german}");
    assert!(
        german.contains("jedem Pane eines Hosts, dessen Profil"),
        "{german}"
    );
}
