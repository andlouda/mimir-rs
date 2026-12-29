//! Mimir's own words for a connection that was not made, in both
//! languages (`docs/SPEC.md`, "SSH und Persistenz", "Wenn die Verbindung
//! nicht zustande kommt").

use mimir_proto::ssh::{
    AcceptedKey, AuthMethod, ConnectFailure, HostKeyFingerprint, KeyFileProblem, KeyToldBy,
    KnownHostsCheck, OnlyChosenBlocked, OtherKeysAnswer, ShellSettingsProblem, SshAuth, SshProfile,
    UnconfirmedWay, WayHop,
};
use mimir_proto::ProfileRestriction;
use mimir_ui::connect_failure::{accepted_words, blocked_words, tested_way, words};

const PRINT: &str = "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s";

/// One failure of every kind, and of every way to log in.
fn every_failure() -> Vec<ConnectFailure> {
    let mut all = Vec::new();
    for way in [SshAuth::Key, SshAuth::Agent, SshAuth::Password] {
        all.push(ConnectFailure::LoginRefused {
            methods: vec![AuthMethod::PublicKey, AuthMethod::Password],
            way,
        });
        all.push(ConnectFailure::LoginRefused {
            methods: vec![],
            way,
        });
    }
    all.extend([
        ConnectFailure::NameUnknown,
        ConnectFailure::PortClosed,
        ConnectFailure::NoAnswer,
        ConnectFailure::NoRoute,
        ConnectFailure::HardwareKey { not_found: true },
        ConnectFailure::HardwareKey { not_found: false },
        ConnectFailure::NoAgent,
        ConnectFailure::HostKeyChanged {
            fingerprint: HostKeyFingerprint::parse(PRINT),
            told_by: KeyToldBy::Handed,
            hop: None,
        },
        ConnectFailure::HostKeyChanged {
            fingerprint: None,
            told_by: KeyToldBy::Terminal,
            hop: None,
        },
        ConnectFailure::OtherKeys {
            offered: vec!["~/.ssh/id_work".to_owned()],
            blocked: None,
            hops: Vec::new(),
        },
        ConnectFailure::OtherKeys {
            offered: vec![],
            blocked: Some(OnlyChosenBlocked::SettingsUnread),
            hops: Vec::new(),
        },
        ConnectFailure::ConnectionNotOurs,
        ConnectFailure::ConnectionNotProved,
        ConnectFailure::Other,
    ]);
    for problem in [
        KeyFileProblem::Missing,
        KeyFileProblem::NotReadable,
        KeyFileProblem::TooOpen,
        KeyFileProblem::NotAKey,
    ] {
        all.push(ConnectFailure::KeyFile { problem });
    }
    for problem in [
        ShellSettingsProblem::Unreadable,
        ShellSettingsProblem::TooLarge,
        ShellSettingsProblem::NotText,
        ShellSettingsProblem::Changed,
        ShellSettingsProblem::NotTaken,
    ] {
        all.push(ConnectFailure::ShellSettings { problem });
    }
    all
}

#[test]
fn every_failure_says_what_happened_and_what_to_do_in_both_languages() {
    for failure in every_failure() {
        let german = words(&failure, "de");
        let english = words(&failure, "en");
        for (locale, said) in [("de", &german), ("en", &english)] {
            assert!(!said.what.is_empty(), "{locale} {failure:?}");
            assert!(!said.todo.is_empty(), "{locale} {failure:?}");
            assert!(!said.below.is_empty(), "{locale} {failure:?}");
            // Without the prefix the Go version doubled ("ssh: ssh: ...").
            for line in said.lines() {
                assert!(!line.trim_start().starts_with("ssh:"), "{locale}: {line}");
                assert!(!line.contains("%{"), "{locale}: a placeholder left: {line}");
            }
        }
        assert_ne!(german.what, english.what, "{failure:?}: German is German");
        assert_ne!(german.todo, english.todo, "{failure:?}");
    }
}

/// The question before a login can be about the file with the shell
/// settings. Whoever did not say yes to it read that no seal vouches for the
/// way, which was not asked.
///
/// Fails if `words` does not look at `shell_settings`.
#[test]
fn a_no_to_the_shell_settings_is_not_called_a_no_to_the_way() {
    let failure = |shell_settings: Option<&str>| ConnectFailure::UnconfirmedWay {
        way: Box::new(UnconfirmedWay {
            host: WayHop {
                user: "dev".to_owned(),
                host: "build.example".to_owned(),
                port: 22,
            },
            jumps: Vec::new(),
            why: ProfileRestriction::ShellSettingsChanged,
            known_hosts: KnownHostsCheck::NotChecked,
            last: None,
            shell_settings: shell_settings.map(str::to_owned),
            shell_diff: None,
        }),
    };
    for locale in ["de", "en"] {
        let shell = words(&failure(Some("/home/me/remote.bashrc")), locale);
        let way = words(&failure(None), locale);
        let text = |key: &str| mimir_ui::text(key, locale);
        assert_eq!(shell.what, text("connect_failure.shell_not_confirmed"));
        assert_eq!(shell.todo, text("connect_failure.todo_shell_not_confirmed"));
        assert_eq!(way.what, text("connect_failure.unconfirmed_way"));
        assert_ne!(shell.what, way.what);
    }
}

/// A profile that keeps the answer "as my SSH settings say" may log in with
/// another key than the chosen one: a passed test must not say "and no other
/// key" then.
///
/// Fails if `tested_way` does not look at the kept answer.
#[test]
fn a_passed_test_claims_no_key_where_others_may_get_in() {
    let mut profile = SshProfile {
        auth: SshAuth::Key,
        key_path: "~/.ssh/id_work".to_owned(),
        ..SshProfile::default()
    };
    let said = tested_way(&profile, &[], "en");
    assert!(said.contains("no other key"), "{said}");
    profile.other_keys = Some(OtherKeysAnswer::OnlyChosen);
    assert_eq!(tested_way(&profile, &[], "en"), said);
    profile.other_keys = Some(OtherKeysAnswer::AsConfigured);
    assert_eq!(
        tested_way(&profile, &[], "en"),
        mimir_ui::text("other_keys.accepted_not_known", "en")
    );
}

#[test]
fn each_kind_has_words_of_its_own() {
    let kinds = [
        ConnectFailure::LoginRefused {
            methods: vec![],
            way: SshAuth::Key,
        },
        ConnectFailure::NameUnknown,
        ConnectFailure::PortClosed,
        ConnectFailure::NoAnswer,
        ConnectFailure::NoRoute,
        ConnectFailure::KeyFile {
            problem: KeyFileProblem::Missing,
        },
        ConnectFailure::HardwareKey { not_found: true },
        ConnectFailure::HardwareKey { not_found: false },
        ConnectFailure::NoAgent,
        ConnectFailure::HostKeyChanged {
            fingerprint: None,
            told_by: KeyToldBy::Terminal,
            hop: None,
        },
        ConnectFailure::OtherKeys {
            offered: vec![],
            blocked: None,
            hops: Vec::new(),
        },
        ConnectFailure::Other,
    ];
    for locale in ["de", "en"] {
        let mut seen: Vec<String> = kinds.iter().map(|kind| words(kind, locale).what).collect();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), kinds.len(), "{locale}: {seen:?}");
    }
    // The way of the profile changes what to do after a refused login.
    let todo = |way| {
        words(
            &ConnectFailure::LoginRefused {
                methods: vec![],
                way,
            },
            "en",
        )
        .todo
    };
    assert_ne!(todo(SshAuth::Key), todo(SshAuth::Agent));
    assert_ne!(todo(SshAuth::Key), todo(SshAuth::Password));
    assert!(todo(SshAuth::Agent).contains("ssh-add -l"));
}

#[test]
fn the_ways_a_host_allows_are_named_in_mimirs_words() {
    let failure = ConnectFailure::LoginRefused {
        methods: vec![AuthMethod::PublicKey, AuthMethod::KeyboardInteractive],
        way: SshAuth::Key,
    };
    for locale in ["de", "en"] {
        let allowed = words(&failure, locale).allowed.expect("named");
        for method in ["method_publickey", "method_keyboard_interactive"] {
            let word = mimir_ui::text(&format!("connect_failure.{method}"), locale);
            assert!(allowed.contains(&word), "{locale}: {allowed}");
        }
        // Never the names the host sent.
        assert!(!allowed.contains("publickey"), "{locale}: {allowed}");
        assert!(
            !allowed.contains("keyboard-interactive"),
            "{locale}: {allowed}"
        );
    }
    // Without a way Mimir knows, nothing is named.
    let none = ConnectFailure::LoginRefused {
        methods: vec![],
        way: SshAuth::Key,
    };
    assert_eq!(words(&none, "en").allowed, None);
}

#[test]
fn a_changed_host_key_says_how_to_check_and_shows_only_the_fingerprint() {
    for locale in ["de", "en"] {
        let with = words(
            &ConnectFailure::HostKeyChanged {
                fingerprint: HostKeyFingerprint::parse(PRINT),
                told_by: KeyToldBy::Handed,
                hop: None,
            },
            locale,
        );
        let shown = with.fingerprint.expect("a line for the fingerprint");
        assert!(shown.contains(PRINT), "{locale}: {shown}");
        // One that only the terminal says is shown as that.
        let by_the_terminal = words(
            &ConnectFailure::HostKeyChanged {
                fingerprint: HostKeyFingerprint::parse(PRINT),
                told_by: KeyToldBy::Terminal,
                hop: None,
            },
            locale,
        );
        let marked = by_the_terminal.fingerprint.expect("a line for it");
        assert!(marked.contains(PRINT), "{locale}: {marked}");
        assert!(marked.contains("erminal"), "{locale}: {marked}");
        assert!(!shown.contains("erminal"), "{locale}: {shown}");
        // How to check, and the tool named, never a command to run.
        assert!(
            with.todo.contains("ssh-keygen -lf"),
            "{locale}: {}",
            with.todo
        );
        assert!(!with.todo.contains("-f '"), "{locale}: {}", with.todo);

        let without = words(
            &ConnectFailure::HostKeyChanged {
                fingerprint: None,
                told_by: KeyToldBy::Terminal,
                hop: None,
            },
            locale,
        );
        let said = without.fingerprint.expect("a line that says there is none");
        assert!(!said.contains("SHA256:"), "{locale}: {said}");
    }
    // Other failures have no line for a fingerprint.
    assert_eq!(words(&ConnectFailure::PortClosed, "en").fingerprint, None);
}

#[test]
fn the_question_about_other_keys_and_the_key_that_got_in_are_said_in_both_languages() {
    let blocked = [
        OnlyChosenBlocked::SettingsUnread,
        OnlyChosenBlocked::JumpInSettings,
        OnlyChosenBlocked::NotCarried,
        OnlyChosenBlocked::NoPlace,
    ];
    let accepted = [
        AcceptedKey::Key {
            fingerprint: PRINT.to_owned(),
            path: Some("/home/me/.ssh/id_work".to_owned()),
            chosen: false,
        },
        AcceptedKey::Key {
            fingerprint: PRINT.to_owned(),
            path: None,
            chosen: false,
        },
        AcceptedKey::Key {
            fingerprint: PRINT.to_owned(),
            path: None,
            chosen: true,
        },
        AcceptedKey::NoKey,
        AcceptedKey::NotKnown,
    ];
    for locale in ["de", "en"] {
        let mut seen: Vec<String> = blocked.iter().map(|b| blocked_words(*b, locale)).collect();
        seen.extend(accepted.iter().map(|key| accepted_words(key, locale)));
        for said in &seen {
            assert!(!said.contains("%{"), "{locale}: a placeholder left: {said}");
        }
        let count = seen.len();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), count, "{locale}: each says its own");
    }
    // The key that got in is named by fingerprint and path, and a key
    // that is not the chosen one says so.
    let other = accepted_words(&accepted[0], "en");
    assert!(
        other.contains(PRINT) && other.contains("/home/me/.ssh/id_work"),
        "{other}"
    );
    assert!(other.contains("not with the chosen one"), "{other}");
    assert_ne!(accepted_words(&accepted[0], "de"), other);
}
