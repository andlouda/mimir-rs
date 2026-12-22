//! Mimir's own words for a connection that was not made, in both
//! languages (`docs/SPEC.md`, "SSH und Persistenz", "Wenn die Verbindung
//! nicht zustande kommt").

use mimir_proto::ssh::{AuthMethod, ConnectFailure, HostKeyFingerprint, KeyFileProblem, SshAuth};
use mimir_ui::connect_failure::words;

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
        },
        ConnectFailure::HostKeyChanged { fingerprint: None },
        ConnectFailure::OtherKeys,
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
        ConnectFailure::HostKeyChanged { fingerprint: None },
        ConnectFailure::OtherKeys,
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
            },
            locale,
        );
        let shown = with.fingerprint.expect("a line for the fingerprint");
        assert!(shown.contains(PRINT), "{locale}: {shown}");
        // How to check, and the tool named, never a command to run.
        assert!(
            with.todo.contains("ssh-keygen -R"),
            "{locale}: {}",
            with.todo
        );
        assert!(!with.todo.contains("-f '"), "{locale}: {}", with.todo);

        let without = words(
            &ConnectFailure::HostKeyChanged { fingerprint: None },
            locale,
        );
        let said = without.fingerprint.expect("a line that says there is none");
        assert!(!said.contains("SHA256:"), "{locale}: {said}");
    }
    // Other failures have no line for a fingerprint.
    assert_eq!(words(&ConnectFailure::PortClosed, "en").fingerprint, None);
}
