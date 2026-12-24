//! The rules of an SSH profile, the import of the profiles of the Go version
//! and the list of the private keys on this machine. What passes here ends
//! up on the command line of `ssh`.

use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use mimir_core::ssh_profile::{
    check, import_go, list_keys, valid_secret_source, ImportError, Imported, ImportedProfile,
    SkipReason, Skipped, MAX_HOST, MAX_IMPORT_BYTES, MAX_IMPORT_PROFILES, MAX_KEYS,
    MAX_KEY_FILE_BYTES, MAX_NAME, MAX_PATH, MAX_SECRET_SOURCE, MAX_USER,
};
use mimir_proto::ssh::{
    SshAuth, SshField, SshFieldProblem, SshJump, SshKey, SshProblem, SshProfile, SshPurpose,
    SshShell,
};
use serde_json::{json, Value};

// ---------------------------------------------------------------- check

/// A profile that keeps every rule.
fn good() -> SshProfile {
    SshProfile {
        name: "Build box".into(),
        host: "10.0.0.5".into(),
        user: "dev".into(),
        ..SshProfile::default()
    }
}

fn with_name(name: &str) -> SshProfile {
    SshProfile {
        name: name.into(),
        ..good()
    }
}

fn with_host(host: &str) -> SshProfile {
    SshProfile {
        host: host.into(),
        ..good()
    }
}

fn with_user(user: &str) -> SshProfile {
    SshProfile {
        user: user.into(),
        ..good()
    }
}

/// A profile that logs in with the key at this path.
fn with_key(key_path: &str) -> SshProfile {
    SshProfile {
        auth: SshAuth::Key,
        key_path: key_path.into(),
        ..good()
    }
}

/// A profile that carries the user's own shell settings from this file.
fn with_settings(shell_settings: &str) -> SshProfile {
    SshProfile {
        shell: SshShell::Own,
        shell_settings: shell_settings.into(),
        ..good()
    }
}

fn bastion() -> SshJump {
    SshJump {
        host: "bastion.example.com".into(),
        user: "jump".into(),
        ..SshJump::default()
    }
}

fn with_jump(jump: SshJump) -> SshProfile {
    SshProfile {
        jumps: vec![jump],
        ..good()
    }
}

fn with_jump_host(host: &str) -> SshProfile {
    with_jump(SshJump {
        host: host.into(),
        ..bastion()
    })
}

fn with_jump_user(user: &str) -> SshProfile {
    with_jump(SshJump {
        user: user.into(),
        ..bastion()
    })
}

/// A profile whose jump host is asked with the key at this path.
fn with_jump_key(key_path: &str) -> SshProfile {
    with_jump(SshJump {
        auth: SshAuth::Key,
        key_path: key_path.into(),
        ..bastion()
    })
}

fn missing(field: SshField) -> SshFieldProblem {
    SshFieldProblem {
        field,
        problem: SshProblem::Missing,
    }
}

fn invalid(field: SshField) -> SshFieldProblem {
    SshFieldProblem {
        field,
        problem: SshProblem::Invalid,
    }
}

fn on_the_way_already(field: SshField) -> SshFieldProblem {
    SshFieldProblem {
        field,
        problem: SshProblem::Twice,
    }
}

fn too_long(field: SshField, max: usize) -> SshFieldProblem {
    SshFieldProblem {
        field,
        problem: SshProblem::TooLong { max },
    }
}

/// What is wrong with a profile; nothing if it passes.
fn problems(profile: &SshProfile) -> Vec<SshFieldProblem> {
    check(profile).err().unwrap_or_default()
}

/// The profile as it would be saved.
#[track_caller]
fn saved(profile: &SshProfile) -> SshProfile {
    check(profile).expect("the profile passes")
}

/// The profile passes and is saved exactly as it is.
#[track_caller]
fn passes_unchanged(profile: SshProfile) {
    assert_eq!(check(&profile), Ok(profile.clone()));
}

#[test]
fn a_good_profile_passes_as_it_is() {
    passes_unchanged(good());
    passes_unchanged(with_key("~/.ssh/id_ed25519"));
    passes_unchanged(with_jump(bastion()));
    passes_unchanged(with_settings("~/.bashrc"));
}

#[test]
fn a_profile_comes_back_with_every_text_trimmed() {
    let typed = SshProfile {
        name: "  Build box ".into(),
        host: " 10.0.0.5\n".into(),
        user: "\tdev ".into(),
        auth: SshAuth::Key,
        key_path: " ~/.ssh/id_ed25519 ".into(),
        jumps: vec![SshJump {
            host: " bastion.example.com ".into(),
            port: 22,
            user: " jump ".into(),
            auth: SshAuth::Key,
            key_path: " ~/.ssh/id_jump\r\n".into(),
            ..SshJump::default()
        }],
        shell: SshShell::Own,
        shell_settings: " ~/.bashrc ".into(),
        secret_source: Some(" vault ".into()),
        ..SshProfile::default()
    };

    assert_eq!(
        saved(&typed),
        SshProfile {
            name: "Build box".into(),
            host: "10.0.0.5".into(),
            user: "dev".into(),
            auth: SshAuth::Key,
            key_path: "~/.ssh/id_ed25519".into(),
            jumps: vec![SshJump {
                host: "bastion.example.com".into(),
                port: 22,
                user: "jump".into(),
                auth: SshAuth::Key,
                key_path: "~/.ssh/id_jump".into(),
                ..SshJump::default()
            }],
            shell: SshShell::Own,
            shell_settings: "~/.bashrc".into(),
            secret_source: Some("vault".into()),
            ..SshProfile::default()
        }
    );
}

#[test]
fn a_saved_profile_passes_again_unchanged() {
    let typed = SshProfile {
        name: " Build box ".into(),
        key_path: "~/.ssh/left_over".into(),
        tmux: false,
        layout_on_host: true,
        shell_settings: "~/.left_over".into(),
        ..with_jump_key(" ~/.ssh/id_jump ")
    };

    let first = saved(&typed);

    assert_ne!(first, typed);
    passes_unchanged(first);
}

#[test]
fn the_id_is_passed_on_as_it_is() {
    let profile = SshProfile {
        id: " not looked at\n".into(),
        ..good()
    };

    assert_eq!(saved(&profile).id, " not looked at\n");
}

#[test]
fn the_switches_and_the_ways_to_log_in_are_passed_on() {
    passes_unchanged(SshProfile {
        port: 2222,
        auth: SshAuth::Password,
        tmux: false,
        agent_host: true,
        shell: SshShell::Clean,
        clipboard_write: true,
        ..good()
    });
}

#[test]
fn a_profile_needs_no_name() {
    passes_unchanged(with_name(""));
    assert_eq!(saved(&with_name("   ")).name, "");
}

#[test]
fn a_name_may_be_in_any_language() {
    passes_unchanged(with_name("Büro, Rechner №2 (東京) – dev@build"));
}

#[test]
fn a_profile_without_a_host_is_refused() {
    assert_eq!(problems(&with_host("")), [missing(SshField::Host)]);
    assert_eq!(problems(&with_host(" \t\n")), [missing(SshField::Host)]);
}

#[test]
fn a_host_with_a_space_is_refused() {
    assert_eq!(problems(&with_host("build box")), [invalid(SshField::Host)]);
    assert_eq!(
        problems(&with_host("10.0.0.5 -oProxyCommand")),
        [invalid(SshField::Host)]
    );
}

#[test]
fn a_host_that_starts_with_a_dash_is_refused() {
    for host in ["-v", "-oProxyCommand", "--", "-", "-10.0.0.5"] {
        assert_eq!(
            problems(&with_host(host)),
            [invalid(SshField::Host)],
            "{host:?}"
        );
    }
}

#[test]
fn a_dash_inside_a_host_is_fine() {
    passes_unchanged(with_host("build-01.example.com"));
    passes_unchanged(with_host("a-"));
}

#[test]
fn a_host_with_an_at_sign_is_refused() {
    assert_eq!(
        problems(&with_host("dev@10.0.0.5")),
        [invalid(SshField::Host)]
    );
}

#[test]
fn a_host_is_one_word_of_ascii_letters_digits_and_five_signs() {
    for host in [
        "[::1]",
        "10.0.0.5/24",
        "ssh://10.0.0.5",
        "host;id",
        "$(id)",
        "`id`",
        "a|b",
        "a&b",
        "a,b",
        "a=b",
        "a'b",
        "a\"b",
        "a\\b",
        "a#b",
        "a*",
        "a?b",
        "<a>",
        "{a}",
        "a!b",
        "~a",
        "a+b",
        "bücher.example",
        "ｅxample.com",
    ] {
        assert_eq!(
            problems(&with_host(host)),
            [invalid(SshField::Host)],
            "{host:?}"
        );
    }
}

#[test]
fn a_host_name_and_an_address_pass() {
    for host in [
        "10.0.0.5",
        "localhost",
        "build-01.example.com",
        "BUILD_01",
        "a",
        "7",
    ] {
        passes_unchanged(with_host(host));
    }
}

#[test]
fn an_ipv6_host_passes_also_with_a_zone() {
    for host in ["::1", "2001:db8::5", "FD00::5", "fe80::1%eth0"] {
        passes_unchanged(with_host(host));
    }
}

#[test]
fn port_0_is_refused() {
    let profile = SshProfile { port: 0, ..good() };

    assert_eq!(problems(&profile), [invalid(SshField::Port)]);
}

#[test]
fn every_port_from_1_to_65535_passes() {
    for port in [1, 22, 2222, 65535] {
        passes_unchanged(SshProfile { port, ..good() });
    }
}

#[test]
fn a_profile_without_a_user_is_refused() {
    assert_eq!(problems(&with_user("")), [missing(SshField::User)]);
    assert_eq!(problems(&with_user("  ")), [missing(SshField::User)]);
}

#[test]
fn a_user_is_one_word_of_ascii_letters_digits_and_six_signs() {
    for user in [
        "dev ops", "dev:x", "dev/x", "dev;id", "$(id)", "`id`", "dev'", "dev\"", "dev=x", "dev,x",
        "dev%x", "dev#", "dev*", "~dev", "dev|x", "dev&", "dév", "dev\0",
    ] {
        assert_eq!(
            problems(&with_user(user)),
            [invalid(SshField::User)],
            "{user:?}"
        );
    }
}

#[test]
fn a_user_passes_also_with_a_domain() {
    for user in [
        "dev",
        "Dev_1",
        "first.last",
        "dev-ops",
        "dev+build",
        "dev@example.com",
        "EXAMPLE\\dev",
        "0",
    ] {
        passes_unchanged(with_user(user));
    }
}

#[test]
fn a_user_that_starts_with_a_dash_is_refused() {
    for user in ["-dev", "-l", "-oProxyCommand", "-"] {
        assert_eq!(
            problems(&with_user(user)),
            [invalid(SshField::User)],
            "{user:?}"
        );
    }
}

#[test]
fn a_login_with_a_key_needs_the_path_of_the_key() {
    assert_eq!(problems(&with_key("")), [missing(SshField::KeyPath)]);
    assert_eq!(problems(&with_key("  ")), [missing(SshField::KeyPath)]);
}

#[test]
fn a_key_path_that_starts_with_a_dash_is_refused() {
    for path in ["-oProxyCommand=id", "-i", "-", "- key"] {
        assert_eq!(
            problems(&with_key(path)),
            [invalid(SshField::KeyPath)],
            "{path:?}"
        );
    }
}

#[test]
fn a_key_path_may_start_at_home_and_have_spaces() {
    for path in [
        "~/.ssh/id_ed25519",
        "/home/dev/my keys/id_rsa",
        "keys/id-ed25519",
        "/home/dév/.ssh/schlüssel",
    ] {
        passes_unchanged(with_key(path));
    }
}

#[test]
fn without_a_login_with_a_key_the_key_path_is_dropped_and_not_looked_at() {
    for auth in [SshAuth::Password, SshAuth::Agent] {
        for left_over in [
            "~/.ssh/id_ed25519".to_owned(),
            "-oProxyCommand=id\n\0".to_owned(),
            "k".repeat(MAX_PATH + 1),
        ] {
            let profile = SshProfile {
                auth,
                key_path: left_over,
                ..good()
            };

            assert_eq!(saved(&profile).key_path, "", "{auth:?}");
        }
    }
}

#[test]
fn a_jump_host_needs_a_host() {
    assert_eq!(problems(&with_jump_host("")), [missing(SshField::JumpHost)]);
    assert_eq!(
        problems(&with_jump_host("  ")),
        [missing(SshField::JumpHost)]
    );
}

#[test]
fn a_jump_host_keeps_the_rules_of_a_host() {
    for host in [
        "bastion example",
        "-bastion",
        "-oProxyCommand",
        "jump@bastion",
        "[::1]",
        "bastion/22",
        "bastion;id",
    ] {
        assert_eq!(
            problems(&with_jump_host(host)),
            [invalid(SshField::JumpHost)],
            "{host:?}"
        );
    }
    for host in ["192.0.2.7", "fe80::1%eth0", "bastion-01.example.com"] {
        passes_unchanged(with_jump_host(host));
    }
}

#[test]
fn port_0_of_a_jump_host_is_refused() {
    let profile = with_jump(SshJump {
        port: 0,
        ..bastion()
    });

    assert_eq!(problems(&profile), [invalid(SshField::JumpPort)]);
}

#[test]
fn a_jump_host_needs_no_user() {
    passes_unchanged(with_jump_user(""));

    let blank = saved(&with_jump_user("  "));
    assert_eq!(blank.jumps[0].user, "");
}

#[test]
fn the_user_of_a_jump_host_keeps_the_rules_of_a_user() {
    for user in ["-jump", "jump user", "jump:x", "jump/x", "$(id)"] {
        assert_eq!(
            problems(&with_jump_user(user)),
            [invalid(SshField::JumpUser)],
            "{user:?}"
        );
    }
    passes_unchanged(with_jump_user("EXAMPLE\\jump.user+1@example.com"));
}

#[test]
fn a_jump_host_with_a_key_needs_the_path_of_the_key() {
    assert_eq!(
        problems(&with_jump_key("")),
        [missing(SshField::JumpKeyPath)]
    );
    assert_eq!(
        problems(&with_jump_key("-i")),
        [invalid(SshField::JumpKeyPath)]
    );
    passes_unchanged(with_jump_key("~/.ssh/id_jump"));
}

#[test]
fn without_a_login_with_a_key_the_key_path_of_a_jump_host_is_dropped() {
    for auth in [SshAuth::Password, SshAuth::Agent] {
        let profile = with_jump(SshJump {
            auth,
            key_path: "-oProxyCommand=id\n".into(),
            ..bastion()
        });

        assert_eq!(saved(&profile).jumps[0].key_path, "", "{auth:?}");
    }
}

#[test]
fn the_target_and_the_jump_host_each_have_their_own_way_to_log_in() {
    let profile = SshProfile {
        auth: SshAuth::Password,
        key_path: "~/.ssh/left_over".into(),
        ..with_jump_key("~/.ssh/id_jump")
    };

    let saved = saved(&profile);

    assert_eq!(saved.auth, SshAuth::Password);
    assert_eq!(saved.key_path, "");
    let jump = &saved.jumps[0];
    assert_eq!(jump.auth, SshAuth::Key);
    assert_eq!(jump.key_path, "~/.ssh/id_jump");
}

#[test]
fn a_jump_host_that_is_the_target_itself_is_refused() {
    assert_eq!(
        problems(&with_jump_host("10.0.0.5")),
        [on_the_way_already(SshField::JumpHost)]
    );
    assert_eq!(
        problems(&with_jump_host(" 10.0.0.5 ")),
        [on_the_way_already(SshField::JumpHost)]
    );

    let other_case = SshProfile {
        host: "Build.Example.com".into(),
        ..with_jump_host("build.example.COM")
    };
    assert_eq!(
        problems(&other_case),
        [on_the_way_already(SshField::JumpHost)]
    );
}

/// Chains of jump hosts. Fails if a hop of a chain were not held to the
/// rules of the first, or its problem not named with its number
/// (`Found::jumps`, `places_twice`).
#[test]
fn every_hop_of_a_chain_keeps_the_rules_and_says_which_one_does_not() {
    use mimir_proto::ssh::HopPart;
    let hop = |number: u8| SshJump {
        host: format!("hop{number}.example.com"),
        slot: number,
        ..bastion()
    };
    let chain = |jumps: Vec<SshJump>| SshProfile { jumps, ..good() };
    passes_unchanged(chain(vec![hop(1), hop(2), hop(3), hop(4), hop(5)]));
    // The order is that of the way, and the place of a secret is none.
    passes_unchanged(chain(vec![hop(3), hop(1)]));

    let host = |number| SshField::of_hop(number, HopPart::Host);
    let no_host = SshJump {
        host: String::new(),
        ..hop(2)
    };
    assert_eq!(problems(&chain(vec![hop(1), no_host])), [missing(host(2))]);
    let again = SshJump { slot: 3, ..hop(1) };
    assert_eq!(
        problems(&chain(vec![hop(1), hop(2), again])),
        [on_the_way_already(host(3))]
    );
    let too_many = SshFieldProblem {
        field: host(6),
        problem: SshProblem::TooMany { max: 5 },
    };
    assert_eq!(problems(&chain((1..=6).map(hop).collect())), [too_many]);
    // Two hops with one place for a secret: the one would get the other's.
    for slot in [1, 0, 17] {
        let wrong = SshJump { slot, ..hop(2) };
        assert_eq!(
            problems(&chain(vec![hop(1), wrong])),
            [invalid(host(2))],
            "{slot}"
        );
    }
}

#[test]
fn the_target_on_another_port_may_be_the_jump_host() {
    passes_unchanged(with_jump(SshJump {
        host: "10.0.0.5".into(),
        port: 2222,
        ..bastion()
    }));
}

#[test]
fn the_users_own_shell_settings_need_a_file() {
    assert_eq!(
        problems(&with_settings("")),
        [missing(SshField::ShellSettings)]
    );
    assert_eq!(
        problems(&with_settings("  ")),
        [missing(SshField::ShellSettings)]
    );
}

#[test]
fn shell_settings_that_start_with_a_dash_are_refused() {
    assert_eq!(
        problems(&with_settings("--rcfile")),
        [invalid(SshField::ShellSettings)]
    );
}

#[test]
fn without_the_users_own_shell_the_settings_file_is_dropped_and_not_looked_at() {
    for shell in [SshShell::Host, SshShell::Clean] {
        for left_over in ["~/.bashrc", "--rcfile\n\0"] {
            let profile = SshProfile {
                shell,
                shell_settings: left_over.into(),
                ..good()
            };

            assert_eq!(saved(&profile).shell_settings, "", "{shell:?}");
        }
    }
}

#[test]
fn the_arrangement_is_not_kept_on_a_host_without_tmux() {
    let profile = SshProfile {
        tmux: false,
        layout_on_host: true,
        ..good()
    };

    let saved = saved(&profile);

    assert!(!saved.tmux);
    assert!(!saved.layout_on_host);
}

#[test]
fn the_arrangement_is_kept_on_a_host_with_tmux() {
    passes_unchanged(SshProfile {
        tmux: true,
        layout_on_host: true,
        ..good()
    });
}

#[test]
fn a_control_character_is_refused_in_every_text() {
    for bad in [
        "a\tb",
        "a\nb",
        "a\rb",
        "a\0b",
        "ab\0",
        "\0ab",
        "a\u{1b}[31mb",
        "a\u{7f}b",
        "a\u{85}b",
    ] {
        for (profile, field) in [
            (with_name(bad), SshField::Name),
            (with_host(bad), SshField::Host),
            (with_user(bad), SshField::User),
            (with_key(bad), SshField::KeyPath),
            (with_jump_host(bad), SshField::JumpHost),
            (with_jump_user(bad), SshField::JumpUser),
            (with_jump_key(bad), SshField::JumpKeyPath),
            (with_settings(bad), SshField::ShellSettings),
        ] {
            assert_eq!(problems(&profile), [invalid(field)], "{bad:?}");
        }
    }
}

#[test]
fn a_line_break_at_the_end_is_trimmed_away_and_not_a_fault() {
    let pasted = SshProfile {
        name: "Build box\n".into(),
        host: "10.0.0.5\r\n".into(),
        user: "dev\n".into(),
        ..good()
    };

    assert_eq!(saved(&pasted), good());
}

#[test]
fn a_character_that_breaks_a_line_or_turns_the_text_around_is_refused() {
    for bad in [
        "key\u{2028}gen",
        "key\u{2029}gen",
        "\u{202e}nip.yek",
        "key\u{202a}gen",
        "key\u{2066}gen\u{2069}",
    ] {
        for (profile, field) in [
            (with_name(bad), SshField::Name),
            (with_key(bad), SshField::KeyPath),
            (with_jump_key(bad), SshField::JumpKeyPath),
            (with_settings(bad), SshField::ShellSettings),
        ] {
            assert_eq!(problems(&profile), [invalid(field)], "{bad:?}");
        }
    }
}

#[test]
fn the_limits_are_these() {
    assert_eq!(
        (MAX_NAME, MAX_HOST, MAX_USER, MAX_PATH, MAX_SECRET_SOURCE),
        (200, 253, 128, 1024, 64)
    );
}

#[test]
fn a_name_has_at_most_200_characters() {
    passes_unchanged(with_name(&"n".repeat(200)));
    assert_eq!(
        problems(&with_name(&"n".repeat(201))),
        [too_long(SshField::Name, 200)]
    );
}

#[test]
fn a_length_counts_characters_and_not_bytes() {
    passes_unchanged(with_name(&"ä".repeat(200)));
    assert_eq!(
        problems(&with_name(&"ä".repeat(201))),
        [too_long(SshField::Name, 200)]
    );
}

#[test]
fn a_length_counts_what_is_left_after_trimming() {
    let padded = format!("   {}   ", "n".repeat(200));

    assert_eq!(saved(&with_name(&padded)).name, "n".repeat(200));
}

#[test]
fn a_host_has_at_most_253_characters() {
    passes_unchanged(with_host(&"h".repeat(253)));
    assert_eq!(
        problems(&with_host(&"h".repeat(254))),
        [too_long(SshField::Host, 253)]
    );
}

#[test]
fn a_user_has_at_most_128_characters() {
    passes_unchanged(with_user(&"u".repeat(128)));
    assert_eq!(
        problems(&with_user(&"u".repeat(129))),
        [too_long(SshField::User, 128)]
    );
}

#[test]
fn a_key_path_has_at_most_1024_characters() {
    passes_unchanged(with_key(&format!("/{}", "k".repeat(1023))));
    assert_eq!(
        problems(&with_key(&format!("/{}", "k".repeat(1024)))),
        [too_long(SshField::KeyPath, 1024)]
    );
}

#[test]
fn the_host_of_a_jump_host_has_at_most_253_characters() {
    passes_unchanged(with_jump_host(&"h".repeat(253)));
    assert_eq!(
        problems(&with_jump_host(&"h".repeat(254))),
        [too_long(SshField::JumpHost, 253)]
    );
}

#[test]
fn the_user_of_a_jump_host_has_at_most_128_characters() {
    passes_unchanged(with_jump_user(&"u".repeat(128)));
    assert_eq!(
        problems(&with_jump_user(&"u".repeat(129))),
        [too_long(SshField::JumpUser, 128)]
    );
}

#[test]
fn the_key_path_of_a_jump_host_has_at_most_1024_characters() {
    passes_unchanged(with_jump_key(&format!("/{}", "k".repeat(1023))));
    assert_eq!(
        problems(&with_jump_key(&format!("/{}", "k".repeat(1024)))),
        [too_long(SshField::JumpKeyPath, 1024)]
    );
}

#[test]
fn the_path_of_the_shell_settings_has_at_most_1024_characters() {
    passes_unchanged(with_settings(&format!("/{}", "s".repeat(1023))));
    assert_eq!(
        problems(&with_settings(&format!("/{}", "s".repeat(1024)))),
        [too_long(SshField::ShellSettings, 1024)]
    );
}

#[test]
fn everything_that_is_wrong_is_reported_at_once_in_the_order_of_the_fields() {
    let wrong = SshProfile {
        name: "n".repeat(201),
        host: String::new(),
        port: 0,
        user: "dev ops".into(),
        auth: SshAuth::Key,
        key_path: "-i".into(),
        jumps: vec![SshJump {
            host: "bastion example".into(),
            port: 0,
            user: "-jump".into(),
            auth: SshAuth::Key,
            key_path: String::new(),
            ..SshJump::default()
        }],
        shell: SshShell::Own,
        shell_settings: "s".repeat(1025),
        ..SshProfile::default()
    };

    assert_eq!(
        problems(&wrong),
        [
            too_long(SshField::Name, 200),
            missing(SshField::Host),
            invalid(SshField::Port),
            invalid(SshField::User),
            invalid(SshField::KeyPath),
            invalid(SshField::JumpHost),
            invalid(SshField::JumpPort),
            invalid(SshField::JumpUser),
            missing(SshField::JumpKeyPath),
            too_long(SshField::ShellSettings, 1024),
        ]
    );
}

#[test]
fn a_field_with_several_faults_is_reported_once() {
    // Too long, with spaces, and starting with a dash.
    let host = "-bad host ".repeat(30);
    let wrong = SshProfile {
        host: host.clone(),
        user: "-dev ops\0".into(),
        // The same as the target, and no host either.
        ..with_jump_host(&host)
    };

    assert_eq!(
        problems(&wrong),
        [
            too_long(SshField::Host, 253),
            invalid(SshField::User),
            too_long(SshField::JumpHost, 253),
        ]
    );
}

#[test]
fn the_source_of_secrets_is_trimmed_and_an_empty_one_is_none() {
    let with_source = |source: Option<&str>| SshProfile {
        secret_source: source.map(str::to_owned),
        ..good()
    };

    assert_eq!(
        saved(&with_source(Some(" vault\n"))).secret_source,
        Some("vault".to_owned())
    );
    assert_eq!(saved(&with_source(Some(""))).secret_source, None);
    assert_eq!(saved(&with_source(Some(" \t"))).secret_source, None);
    assert_eq!(saved(&with_source(None)).secret_source, None);
}

#[test]
fn check_leaves_the_name_of_a_source_of_secrets_to_its_own_rule() {
    let profile = SshProfile {
        secret_source: Some("not/a name".into()),
        ..good()
    };

    passes_unchanged(profile);
    assert!(!valid_secret_source("not/a name"));
}

#[test]
fn a_source_of_secrets_is_named_with_ascii_letters_digits_dashes_and_underscores() {
    let longest = "s".repeat(64);
    for name in ["local", "vault-1", "Key_Ring", "0", "-", longest.as_str()] {
        assert!(valid_secret_source(name), "{name:?}");
    }

    let too_long = "s".repeat(65);
    for name in [
        "",
        " ",
        "a b",
        " vault",
        "vault ",
        "vault\n",
        "a/b",
        "a.b",
        "a:b",
        "../vault",
        "tresor-ä",
        "a\0",
        too_long.as_str(),
    ] {
        assert!(!valid_secret_source(name), "{name:?}");
    }
}

// ------------------------------------------------- import from the Go version

/// A file as the Go version wrote it. Every value is invented.
const GO_FILE: &str = r#"[
  {
    "id": "0b6f6a52-6c0e-4a5b-9a2e-3a1f4e6d7c80",
    "name": "Build box",
    "host": "10.0.0.5",
    "port": 22,
    "username": "dev",
    "authMethod": "password",
    "keyPath": "",
    "jumpHostEnabled": false,
    "jumpHost": "",
    "jumpPort": 0,
    "jumpUsername": "",
    "jumpAuthMethod": "",
    "jumpKeyPath": "",
    "useTmux": true,
    "agentHost": true,
    "layoutOnHost": true,
    "rcMode": "remote-default",
    "rcSnippet": "",
    "createdAt": "2026-03-01T09:30:00Z"
  },
  {
    "id": "c2d1e0f9-8a7b-4c6d-9e5f-4a3b2c1d0e9f",
    "name": "Behind the bastion",
    "host": "app-01.internal.example.com",
    "port": 2222,
    "username": "deploy",
    "authMethod": "key",
    "keyPath": "~/.ssh/id_ed25519",
    "jumpHostEnabled": true,
    "jumpHost": "bastion.example.com",
    "jumpPort": 22,
    "jumpUsername": "jump",
    "jumpAuthMethod": "agent",
    "jumpKeyPath": "",
    "useTmux": false,
    "agentHost": false,
    "layoutOnHost": true,
    "rcMode": "local-snippet",
    "rcSnippet": "~/.config/shell/remote.sh"
  },
  {
    "id": "9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d",
    "name": "Pi in the lab",
    "host": "fd00::5",
    "username": "pi",
    "authMethod": "agent",
    "useTmux": null,
    "rcMode": "mimir"
  }
]"#;

fn import(entries: Value) -> Imported {
    import_go(&entries.to_string()).expect("a list of profiles")
}

/// The profile of a file with this one entry.
#[track_caller]
fn imported(entry: Value) -> SshProfile {
    let mut imported = import(json!([entry]));
    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);
    assert_eq!(imported.profiles.len(), 1);
    imported.profiles.remove(0).profile
}

/// Why the one entry of a file was left out.
#[track_caller]
fn skipped(entry: Value) -> SkipReason {
    let mut imported = import(json!([entry]));
    assert!(imported.profiles.is_empty(), "{:?}", imported.profiles);
    assert_eq!(imported.skipped.len(), 1);
    imported.skipped.remove(0).reason
}

/// What the Go version made of an entry with nothing but a host and a user.
fn bare() -> SshProfile {
    SshProfile {
        id: String::new(),
        name: String::new(),
        host: "10.0.0.5".into(),
        port: 22,
        user: "dev".into(),
        auth: SshAuth::Password,
        key_path: String::new(),
        jumps: Vec::new(),
        tmux: true,
        agent_host: false,
        layout_on_host: false,
        shell: SshShell::Host,
        shell_settings: String::new(),
        clipboard_write: false,
        secret_source: None,
        hooks: false,
        hooks_declined: false,
        hooks_check: false,
        // The Go version knew no kinds: never a guess.
        purpose: None,
        hooks_record: Default::default(),
        agents: Default::default(),
        login: Default::default(),
        other_keys: None,
        approval_sets: Vec::new(),
        hooks_mode: Default::default(),
        bar_set: None,
    }
}

/// An entry with a host, a user and these other keys.
fn entry_with(more: Value) -> Value {
    let mut entry = json!({"host": "10.0.0.5", "username": "dev"});
    for (key, value) in more.as_object().expect("an object") {
        entry[key.as_str()] = value.clone();
    }
    entry
}

#[test]
fn a_file_of_the_go_version_is_imported() {
    let imported = import_go(GO_FILE).unwrap();

    assert!(imported.skipped.is_empty(), "{:?}", imported.skipped);
    assert_eq!(
        imported.profiles,
        [
            ImportedProfile {
                go_id: "0b6f6a52-6c0e-4a5b-9a2e-3a1f4e6d7c80".into(),
                profile: SshProfile {
                    name: "Build box".into(),
                    agent_host: true,
                    layout_on_host: true,
                    ..bare()
                },
            },
            ImportedProfile {
                go_id: "c2d1e0f9-8a7b-4c6d-9e5f-4a3b2c1d0e9f".into(),
                profile: SshProfile {
                    name: "Behind the bastion".into(),
                    host: "app-01.internal.example.com".into(),
                    port: 2222,
                    user: "deploy".into(),
                    auth: SshAuth::Key,
                    key_path: "~/.ssh/id_ed25519".into(),
                    jumps: vec![SshJump {
                        host: "bastion.example.com".into(),
                        port: 22,
                        user: "jump".into(),
                        auth: SshAuth::Agent,
                        key_path: String::new(),
                        ..SshJump::default()
                    }],
                    tmux: false,
                    // Was on in the Go version; there is no tmux to keep it in.
                    layout_on_host: false,
                    shell: SshShell::Own,
                    shell_settings: "~/.config/shell/remote.sh".into(),
                    ..bare()
                },
            },
            ImportedProfile {
                go_id: "9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d".into(),
                profile: SshProfile {
                    name: "Pi in the lab".into(),
                    host: "fd00::5".into(),
                    user: "pi".into(),
                    auth: SshAuth::Agent,
                    shell: SshShell::Clean,
                    ..bare()
                },
            },
        ]
    );
}

#[test]
fn an_entry_with_only_a_host_and_a_user_gets_what_the_go_version_assumed() {
    assert_eq!(
        imported(json!({"host": "10.0.0.5", "username": "dev"})),
        bare()
    );
}

#[test]
fn a_key_that_is_null_counts_as_absent() {
    let entry = json!({
        "id": null,
        "name": null,
        "host": "10.0.0.5",
        "port": null,
        "username": "dev",
        "authMethod": null,
        "keyPath": null,
        "jumpHostEnabled": null,
        "jumpHost": null,
        "useTmux": null,
        "agentHost": null,
        "layoutOnHost": null,
        "rcMode": null,
        "rcSnippet": null,
    });

    assert_eq!(imported(entry), bare());
}

#[test]
fn an_imported_profile_gets_no_id_and_keeps_the_old_one_beside_it() {
    let with_id = import(json!([
        {"id": "0b6f6a52-6c0e-4a5b-9a2e-3a1f4e6d7c80", "host": "10.0.0.5", "username": "dev"},
        {"host": "10.0.0.6", "username": "dev"},
    ]));

    assert_eq!(
        with_id.profiles[0].go_id,
        "0b6f6a52-6c0e-4a5b-9a2e-3a1f4e6d7c80"
    );
    assert_eq!(with_id.profiles[0].profile.id, "");
    assert_eq!(with_id.profiles[1].go_id, "");
    assert_eq!(with_id.profiles[1].profile.id, "");
}

#[test]
fn an_id_that_could_not_be_one_of_the_go_version_makes_the_entry_no_profile() {
    let too_long = "a".repeat(65);
    for id in [
        "../../etc/passwd",
        "-rf",
        "two words",
        "0b6f6a52\n",
        "{0b6f6a52}",
        too_long.as_str(),
    ] {
        assert_eq!(
            skipped(entry_with(json!({"id": id}))),
            SkipReason::NotAProfile,
            "{id:?}"
        );
    }
}

#[test]
fn port_0_of_the_go_version_is_port_22() {
    assert_eq!(imported(entry_with(json!({"port": 0}))).port, 22);
    assert_eq!(imported(entry_with(json!({"port": 2222}))).port, 2222);
    assert_eq!(imported(entry_with(json!({"port": 65535}))).port, 65535);
}

#[test]
fn a_port_that_is_no_port_is_a_problem_of_the_port_field() {
    for port in [
        json!(65536),
        json!(70000),
        json!(-1),
        json!(22.5),
        json!(1e10),
        json!("22"),
        json!(true),
        json!([22]),
        json!({"port": 22}),
    ] {
        assert_eq!(
            skipped(entry_with(json!({"port": port.clone()}))),
            SkipReason::Problems(vec![invalid(SshField::Port)]),
            "{port}"
        );
    }
}

#[test]
fn a_jump_port_that_is_no_port_is_a_problem_of_that_field() {
    for port in [json!(65536), json!(-22), json!(0.5), json!("22")] {
        let entry = entry_with(json!({
            "jumpHostEnabled": true,
            "jumpHost": "bastion.example.com",
            "jumpPort": port.clone(),
        }));

        assert_eq!(
            skipped(entry),
            SkipReason::Problems(vec![invalid(SshField::JumpPort)]),
            "{port}"
        );
    }
}

#[test]
fn a_login_without_a_method_asked_for_a_password_in_the_go_version() {
    assert_eq!(
        imported(entry_with(json!({"authMethod": ""}))).auth,
        SshAuth::Password
    );
    assert_eq!(imported(entry_with(json!({}))).auth, SshAuth::Password);
}

#[test]
fn the_three_ways_to_log_in_are_taken_over() {
    assert_eq!(
        imported(entry_with(json!({"authMethod": "password"}))).auth,
        SshAuth::Password
    );
    assert_eq!(
        imported(entry_with(json!({"authMethod": "agent"}))).auth,
        SshAuth::Agent
    );

    let with_key = imported(entry_with(
        json!({"authMethod": "key", "keyPath": "~/.ssh/id_ed25519"}),
    ));
    assert_eq!(with_key.auth, SshAuth::Key);
    assert_eq!(with_key.key_path, "~/.ssh/id_ed25519");
}

#[test]
fn an_unknown_way_to_log_in_is_skipped_and_never_becomes_a_login_with_a_password() {
    for method in [
        json!("publickey"),
        json!("kerberos"),
        json!("Password"),
        json!("KEY"),
        json!(" key"),
        json!("none"),
        json!(1),
        json!(true),
        json!(["key"]),
    ] {
        let imported = import(json!([{
            "name": "Build box",
            "host": "10.0.0.5",
            "username": "dev",
            "authMethod": method.clone(),
        }]));

        assert!(imported.profiles.is_empty(), "{method}");
        assert_eq!(
            imported.skipped,
            [Skipped {
                index: 0,
                name: "Build box".into(),
                reason: SkipReason::UnknownAuth,
            }],
            "{method}"
        );
    }
}

#[test]
fn an_unknown_way_to_log_in_at_the_jump_host_is_skipped_too() {
    let entry = entry_with(json!({
        "jumpHostEnabled": true,
        "jumpHost": "bastion.example.com",
        "jumpAuthMethod": "publickey",
    }));

    assert_eq!(skipped(entry), SkipReason::UnknownAuth);
}

#[test]
fn a_jump_host_that_is_not_switched_on_is_ignored_whatever_it_says() {
    for switch in [json!(false), json!(null)] {
        let entry = entry_with(json!({
            "jumpHostEnabled": switch,
            "jumpHost": "bastion example",
            "jumpPort": 70000,
            "jumpUsername": "-jump",
            "jumpAuthMethod": "publickey",
            "jumpKeyPath": 5,
        }));

        assert_eq!(imported(entry), bare());
    }

    let without_the_switch = entry_with(json!({"jumpHost": "bastion.example.com"}));
    assert_eq!(imported(without_the_switch), bare());
}

#[test]
fn a_jump_host_gets_what_the_go_version_assumed() {
    let entry = entry_with(json!({"jumpHostEnabled": true, "jumpHost": "bastion.example.com"}));

    assert_eq!(
        imported(entry).jumps,
        [SshJump {
            host: "bastion.example.com".into(),
            port: 22,
            user: String::new(),
            auth: SshAuth::Password,
            key_path: String::new(),
            ..SshJump::default()
        }]
    );
}

#[test]
fn a_jump_host_is_taken_over_with_its_port_user_and_key() {
    let entry = entry_with(json!({
        "jumpHostEnabled": true,
        "jumpHost": "bastion.example.com",
        "jumpPort": 2200,
        "jumpUsername": "jump",
        "jumpAuthMethod": "key",
        "jumpKeyPath": "~/.ssh/id_jump",
    }));

    assert_eq!(
        imported(entry).jumps,
        [SshJump {
            host: "bastion.example.com".into(),
            port: 2200,
            user: "jump".into(),
            auth: SshAuth::Key,
            key_path: "~/.ssh/id_jump".into(),
            ..SshJump::default()
        }]
    );
}

#[test]
fn a_jump_host_that_is_switched_on_and_has_no_host_is_a_problem() {
    assert_eq!(
        skipped(entry_with(json!({"jumpHostEnabled": true}))),
        SkipReason::Problems(vec![missing(SshField::JumpHost)])
    );
}

#[test]
fn the_rc_modes_become_the_three_shells() {
    for (mode, shell) in [
        ("off", SshShell::Host),
        ("remote-default", SshShell::Host),
        ("mimir", SshShell::Clean),
        ("local-snippet", SshShell::Own),
    ] {
        let entry = entry_with(json!({"rcMode": mode, "rcSnippet": "~/.config/shell/remote.sh"}));

        assert_eq!(imported(entry).shell, shell, "{mode}");
    }
}

#[test]
fn an_rc_mode_nobody_knows_is_the_shell_of_the_host() {
    for mode in ["", "MIMIR", "local", "something-new", " mimir"] {
        let entry = entry_with(json!({"rcMode": mode, "rcSnippet": "~/.config/shell/remote.sh"}));

        let profile = imported(entry);

        assert_eq!(profile.shell, SshShell::Host, "{mode:?}");
        assert_eq!(profile.shell_settings, "", "{mode:?}");
    }
}

#[test]
fn a_local_snippet_is_the_file_with_the_users_own_settings() {
    let entry = entry_with(json!({
        "rcMode": "local-snippet",
        "rcSnippet": " ~/.config/shell/remote.sh ",
    }));

    let profile = imported(entry);

    assert_eq!(profile.shell, SshShell::Own);
    assert_eq!(profile.shell_settings, "~/.config/shell/remote.sh");
}

#[test]
fn a_local_snippet_without_a_file_is_the_bashrc() {
    for more in [
        json!({"rcMode": "local-snippet"}),
        json!({"rcMode": "local-snippet", "rcSnippet": ""}),
        json!({"rcMode": "local-snippet", "rcSnippet": "  "}),
        json!({"rcMode": "local-snippet", "rcSnippet": null}),
    ] {
        let profile = imported(entry_with(more));

        assert_eq!(profile.shell, SshShell::Own);
        assert_eq!(profile.shell_settings, "~/.bashrc");
    }
}

#[test]
fn only_the_users_own_shell_keeps_the_file_with_settings() {
    for mode in ["off", "remote-default", "mimir"] {
        let entry = entry_with(json!({"rcMode": mode, "rcSnippet": "~/.config/shell/remote.sh"}));

        assert_eq!(imported(entry).shell_settings, "", "{mode}");
    }
}

#[test]
fn tmux_is_on_unless_the_go_version_switched_it_off() {
    assert!(imported(entry_with(json!({}))).tmux);
    assert!(imported(entry_with(json!({"useTmux": null}))).tmux);
    assert!(imported(entry_with(json!({"useTmux": true}))).tmux);
    assert!(!imported(entry_with(json!({"useTmux": false}))).tmux);
}

#[test]
fn the_switches_for_agents_and_for_the_arrangement_are_taken_over() {
    let profile = imported(entry_with(json!({"agentHost": true, "layoutOnHost": true})));

    assert!(profile.agent_host);
    assert!(profile.layout_on_host);
}

#[test]
fn no_imported_profile_lets_the_host_write_to_the_clipboard() {
    let profile = imported(entry_with(
        json!({"clipboardWrite": true, "clipboard_write": true, "osc52": true}),
    ));

    assert!(!profile.clipboard_write);
    assert_eq!(profile.secret_source, None);
}

#[test]
fn keys_the_go_version_did_not_have_are_ignored() {
    let entry = entry_with(json!({
        "color": "red",
        "lastUsed": 1766000000,
        "tags": ["lab", "pi"],
        "forwardings": [{"local": 8080, "remote": 80}],
        "id_": "x",
    }));

    assert_eq!(imported(entry), bare());
}

#[test]
fn a_password_in_the_file_is_not_taken_over() {
    let imported = import(json!([entry_with(
        json!({"password": "invented-word", "passphrase": "invented-word"})
    )]));

    assert_eq!(imported.profiles.len(), 1);
    assert!(!format!("{imported:?}").contains("invented-word"));
}

#[test]
fn an_imported_profile_is_checked_and_comes_back_trimmed() {
    let entry = json!({
        "name": " Build box ",
        "host": " 10.0.0.5\n",
        "username": " dev ",
        "authMethod": "password",
        "keyPath": "~/.ssh/left_over",
        "useTmux": false,
        "layoutOnHost": true,
    });

    assert_eq!(
        imported(entry),
        SshProfile {
            name: "Build box".into(),
            tmux: false,
            ..bare()
        }
    );
}

#[test]
fn an_entry_that_breaks_the_rules_is_skipped_with_everything_that_is_wrong() {
    let entry = json!({
        "name": "Broken",
        "host": "",
        "port": 70000,
        "username": "dev ops",
        "authMethod": "key",
    });

    assert_eq!(
        skipped(entry),
        SkipReason::Problems(vec![
            missing(SshField::Host),
            invalid(SshField::Port),
            invalid(SshField::User),
            missing(SshField::KeyPath),
        ])
    );
}

#[test]
fn an_entry_that_is_no_object_is_no_profile() {
    let imported = import(json!([5, "text", null, true, ["10.0.0.5", "dev"]]));

    assert!(imported.profiles.is_empty(), "{:?}", imported.profiles);
    assert_eq!(
        imported.skipped,
        (0..5)
            .map(|index| Skipped {
                index,
                name: String::new(),
                reason: SkipReason::NotAProfile,
            })
            .collect::<Vec<_>>()
    );
}

#[test]
fn an_entry_with_a_value_of_the_wrong_kind_is_no_profile() {
    for more in [
        json!({"id": 7}),
        json!({"name": {"de": "Rechner"}}),
        json!({"host": 5}),
        json!({"username": ["dev"]}),
        json!({"keyPath": false}),
        json!({"useTmux": "yes"}),
        json!({"agentHost": 1}),
        json!({"layoutOnHost": "true"}),
        json!({"rcMode": 3}),
        json!({"rcSnippet": ["~/.bashrc"]}),
        json!({"jumpHostEnabled": 1}),
        json!({"jumpHostEnabled": true, "jumpHost": 5}),
        json!({"jumpHostEnabled": true, "jumpHost": "bastion.example.com", "jumpUsername": 5}),
        json!({"jumpHostEnabled": true, "jumpHost": "bastion.example.com", "jumpKeyPath": 5}),
    ] {
        assert_eq!(
            skipped(entry_with(more.clone())),
            SkipReason::NotAProfile,
            "{more}"
        );
    }
}

#[test]
fn a_broken_entry_does_not_stop_the_others() {
    let imported = import(json!([
        {"name": "First", "host": "10.0.0.5", "username": "dev"},
        "not a profile",
        {"name": "No host", "username": "dev"},
        {"name": "Odd login", "host": "10.0.0.6", "username": "dev", "authMethod": "kerberos"},
        {"name": "Last", "host": "10.0.0.7", "username": "dev"},
    ]));

    let names: Vec<&str> = imported
        .profiles
        .iter()
        .map(|imported| imported.profile.name.as_str())
        .collect();
    assert_eq!(names, ["First", "Last"]);
    assert_eq!(
        imported.skipped,
        [
            Skipped {
                index: 1,
                name: String::new(),
                reason: SkipReason::NotAProfile,
            },
            Skipped {
                index: 2,
                name: "No host".into(),
                reason: SkipReason::Problems(vec![missing(SshField::Host)]),
            },
            Skipped {
                index: 3,
                name: "Odd login".into(),
                reason: SkipReason::UnknownAuth,
            },
        ]
    );
}

#[test]
fn the_name_of_a_skipped_entry_is_cut_to_200_characters_and_loses_what_no_name_may_have() {
    let name = format!("  \u{1b}[31m{}\u{202e}\n", "n".repeat(300));
    let imported = import(json!([{"name": name, "authMethod": "kerberos"}]));

    let shown = &imported.skipped[0].name;

    assert_eq!(*shown, format!("[31m{}", "n".repeat(196)));
    assert_eq!(shown.chars().count(), 200);
}

#[test]
fn a_skipped_entry_without_a_name_is_shown_without_one() {
    for entry in [
        json!({"authMethod": "kerberos"}),
        json!({"name": 5, "authMethod": "kerberos"}),
        json!({"name": null, "authMethod": "kerberos"}),
        json!({"name": " \n", "authMethod": "kerberos"}),
    ] {
        let imported = import(json!([entry]));

        assert_eq!(imported.skipped[0].name, "");
    }
}

#[test]
fn an_empty_list_has_no_profiles() {
    assert_eq!(import_go("[]"), Ok(Imported::default()));
    assert_eq!(import_go(" [ ]\n"), Ok(Imported::default()));
}

#[test]
fn a_file_that_is_no_list_is_refused() {
    for text in [
        "",
        " ",
        "{}",
        r#"{"host": "10.0.0.5", "username": "dev"}"#,
        r#""text""#,
        "5",
        "true",
        "not json",
        r#"[{"host": "10.0.0.5""#,
        "[1, 2",
        "[]]",
        "[] []",
    ] {
        assert_eq!(import_go(text), Err(ImportError::NotAList), "{text:?}");
    }
}

#[test]
fn a_file_nested_without_end_is_refused_and_does_not_crash() {
    let open = "[".repeat(100_000);
    assert_eq!(import_go(&open), Err(ImportError::NotAList));

    let closed = format!("{}{}", "[".repeat(5_000), "]".repeat(5_000));
    assert_eq!(import_go(&closed), Err(ImportError::NotAList));
}

#[test]
fn a_file_of_one_mebibyte_is_read_and_a_larger_one_is_not() {
    assert_eq!(MAX_IMPORT_BYTES, 1 << 20);
    let entry = r#"{"host": "10.0.0.5", "username": "dev"}"#;
    let padding = " ".repeat(MAX_IMPORT_BYTES - entry.len() - 2);

    let at_the_limit = format!("[{entry}{padding}]");
    assert_eq!(at_the_limit.len(), MAX_IMPORT_BYTES);
    assert_eq!(import_go(&at_the_limit).unwrap().profiles.len(), 1);

    let over_the_limit = format!("[{entry}{padding} ]");
    assert_eq!(import_go(&over_the_limit), Err(ImportError::TooLarge));
}

#[test]
fn a_file_with_1000_entries_is_read_and_one_with_more_is_not() {
    assert_eq!(MAX_IMPORT_PROFILES, 1000);
    let entry = json!({"host": "10.0.0.5", "username": "dev"});

    let full = Value::Array(vec![entry.clone(); MAX_IMPORT_PROFILES]).to_string();
    assert_eq!(import_go(&full).unwrap().profiles.len(), 1000);

    let too_many = Value::Array(vec![entry; MAX_IMPORT_PROFILES + 1]).to_string();
    assert_eq!(import_go(&too_many), Err(ImportError::TooMany));
}

#[test]
fn entries_that_are_skipped_count_towards_the_limit_too() {
    let too_many = Value::Array(vec![json!(null); MAX_IMPORT_PROFILES + 1]).to_string();

    assert_eq!(import_go(&too_many), Err(ImportError::TooMany));
}

#[test]
fn the_reason_a_file_is_refused_never_quotes_the_file() {
    let marker = "internal.example.com";
    let no_list = format!(r#"[{{"host": "{marker}""#);
    let too_many = vec![json!({"host": marker}); MAX_IMPORT_PROFILES + 1];
    let too_many = Value::Array(too_many).to_string();
    let too_large = format!(
        r#"[{{"host": "{marker}"}}{}]"#,
        " ".repeat(MAX_IMPORT_BYTES)
    );

    for (text, expected) in [
        (no_list, ImportError::NotAList),
        (too_many, ImportError::TooMany),
        (too_large, ImportError::TooLarge),
    ] {
        let error = import_go(&text).unwrap_err();

        assert_eq!(error, expected);
        let said = format!("{error} {error:?}");
        assert!(!said.contains(marker), "{said}");
        assert!(!error.to_string().is_empty());
    }
}

#[test]
fn the_reason_names_the_limit_that_was_passed() {
    assert!(ImportError::TooLarge.to_string().contains("1048576"));
    assert!(ImportError::TooMany.to_string().contains("1000"));
}

// ---------------------------------------------------------- private keys

const RSA: &str = "-----BEGIN RSA PRIVATE KEY-----";
const EC: &str = "-----BEGIN EC PRIVATE KEY-----";
const DSA: &str = "-----BEGIN DSA PRIVATE KEY-----";
const OPENSSH: &str = "-----BEGIN OPENSSH PRIVATE KEY-----";
const PKCS8: &str = "-----BEGIN PRIVATE KEY-----";
const PKCS8_ENCRYPTED: &str = "-----BEGIN ENCRYPTED PRIVATE KEY-----";

/// A file that begins like a private key and holds none.
fn key_file(directory: &Path, name: &str, first_line: &str) {
    std::fs::write(directory.join(name), format!("{first_line}\nnot a key\n")).unwrap();
}

/// The public half beside `name`: the word for its kind, and no key either.
fn public_key_file(directory: &Path, name: &str, kind: &str) {
    std::fs::write(
        directory.join(format!("{name}.pub")),
        format!("{kind} not-a-key dev@example\n"),
    )
    .unwrap();
}

/// The keys of a directory, each as the name of its file and its kind.
fn keys_in(directory: &Path) -> Vec<String> {
    list_keys(directory)
        .into_iter()
        .map(|key| {
            let name = Path::new(&key.path).file_name().unwrap().to_str().unwrap();
            format!("{name} {}", key.kind)
        })
        .collect()
}

#[test]
fn the_kind_of_a_key_in_an_old_format_is_in_its_first_line() {
    let directory = tempfile::tempdir().unwrap();
    key_file(directory.path(), "id_rsa", RSA);
    key_file(directory.path(), "id_ecdsa", EC);
    key_file(directory.path(), "id_dsa", DSA);

    assert_eq!(
        keys_in(directory.path()),
        ["id_dsa dsa", "id_ecdsa ecdsa", "id_rsa rsa"]
    );
}

#[test]
fn the_kind_of_an_openssh_key_is_in_the_public_key_beside_it() {
    for (word, kind) in [
        ("ssh-ed25519", "ed25519"),
        ("ecdsa-sha2-nistp256", "ecdsa"),
        ("ecdsa-sha2-nistp384", "ecdsa"),
        ("ecdsa-sha2-nistp521", "ecdsa"),
        ("ssh-rsa", "rsa"),
        ("ssh-dss", "dsa"),
        ("sk-ssh-ed25519@openssh.com", "ed25519-sk"),
        ("sk-ecdsa-sha2-nistp256@openssh.com", "ecdsa-sk"),
    ] {
        let directory = tempfile::tempdir().unwrap();
        key_file(directory.path(), "id_work", OPENSSH);
        public_key_file(directory.path(), "id_work", word);

        assert_eq!(
            keys_in(directory.path()),
            [format!("id_work {kind}")],
            "{word}"
        );
    }
}

#[test]
fn an_openssh_key_without_a_public_key_beside_it_is_of_the_kind_openssh() {
    let directory = tempfile::tempdir().unwrap();
    key_file(directory.path(), "id_alone", OPENSSH);
    // The public key of another key says nothing about this one.
    key_file(directory.path(), "id_other", RSA);
    public_key_file(directory.path(), "id_other", "ssh-ed25519");

    assert_eq!(
        keys_in(directory.path()),
        ["id_alone openssh", "id_other rsa"]
    );
}

#[test]
fn an_openssh_key_beside_a_public_key_nobody_knows_is_of_the_kind_openssh() {
    let directory = tempfile::tempdir().unwrap();
    key_file(directory.path(), "id_empty", OPENSSH);
    std::fs::write(directory.path().join("id_empty.pub"), "").unwrap();
    key_file(directory.path(), "id_new", OPENSSH);
    public_key_file(directory.path(), "id_new", "ssh-something-new");
    key_file(directory.path(), "id_odd", OPENSSH);
    std::fs::create_dir(directory.path().join("id_odd.pub")).unwrap();
    key_file(directory.path(), "id_wordless", OPENSSH);
    std::fs::write(directory.path().join("id_wordless.pub"), "x".repeat(500)).unwrap();

    assert_eq!(
        keys_in(directory.path()),
        [
            "id_empty openssh",
            "id_new openssh",
            "id_odd openssh",
            "id_wordless openssh"
        ]
    );
}

#[test]
fn a_key_in_pkcs8_is_of_the_kind_openssh() {
    let directory = tempfile::tempdir().unwrap();
    key_file(directory.path(), "plain.pem", PKCS8);
    key_file(directory.path(), "protected.pem", PKCS8_ENCRYPTED);

    assert_eq!(
        keys_in(directory.path()),
        ["plain.pem openssh", "protected.pem openssh"]
    );
}

#[test]
fn a_key_is_named_by_its_full_path() {
    let directory = tempfile::tempdir().unwrap();
    key_file(directory.path(), "id_rsa", RSA);

    assert_eq!(
        list_keys(directory.path()),
        [SshKey {
            path: directory.path().join("id_rsa").to_str().unwrap().to_owned(),
            kind: "rsa".into(),
        }]
    );
}

#[test]
fn the_other_files_of_an_ssh_directory_are_left_out_by_their_names() {
    let directory = tempfile::tempdir().unwrap();
    for name in [
        "id_rsa.pub",
        "id_rsa-cert.pub",
        "known_hosts",
        "known_hosts.old",
        "config",
        "authorized_keys",
        "authorized_keys2",
        "environment",
        ".hidden",
    ] {
        // Even one that begins like a key.
        key_file(directory.path(), name, RSA);
    }
    key_file(directory.path(), "id_rsa", RSA);
    key_file(directory.path(), "config.work", RSA);

    assert_eq!(keys_in(directory.path()), ["config.work rsa", "id_rsa rsa"]);
}

#[test]
fn a_file_that_does_not_begin_like_a_key_is_left_out() {
    let directory = tempfile::tempdir().unwrap();
    let write = |name: &str, content: &str| {
        std::fs::write(directory.path().join(name), content).unwrap();
    };
    write("notes.txt", "remember the milk\n");
    write("empty", "");
    write("second_line", &format!("\n{RSA}\nnot a key\n"));
    write("indented", &format!(" {RSA}\nnot a key\n"));
    write("lower_case", "-----begin rsa private key-----\nnot a key\n");
    write(
        "one_dash_short",
        "-----BEGIN RSA PRIVATE KEY----\nnot a key\n",
    );
    write("longer", &format!("{RSA}-----\nnot a key\n"));
    write("twice", &format!("{RSA}{RSA}\nnot a key\n"));
    write("public", "ssh-ed25519 not-a-key dev@example\n");
    write("certificate", "-----BEGIN CERTIFICATE-----\nnot a key\n");
    write("no_line_end", &"-".repeat(5_000));
    std::fs::write(directory.path().join("binary"), [0xff_u8, 0xfe, 0x00, 0x0a]).unwrap();

    assert_eq!(keys_in(directory.path()), Vec::<String>::new());
}

#[test]
fn a_key_with_the_line_ends_of_windows_or_with_none_is_a_key() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("from_windows"),
        format!("{RSA}\r\nnot a key\r\n"),
    )
    .unwrap();
    std::fs::write(directory.path().join("one_line"), EC).unwrap();

    assert_eq!(
        keys_in(directory.path()),
        ["from_windows rsa", "one_line ecdsa"]
    );
}

#[test]
fn a_directory_is_left_out_and_not_searched() {
    let directory = tempfile::tempdir().unwrap();
    let inner = directory.path().join("id_rsa");
    std::fs::create_dir(&inner).unwrap();
    key_file(&inner, "id_ed25519", OPENSSH);
    key_file(&inner, "id_rsa", RSA);

    assert_eq!(keys_in(directory.path()), Vec::<String>::new());
}

#[test]
fn a_file_of_64_kib_may_be_a_key_and_a_larger_one_is_left_out() {
    assert_eq!(MAX_KEY_FILE_BYTES, 64 * 1024);
    let limit = 64 * 1024;
    let mut at_the_limit = format!("{RSA}\n");
    while at_the_limit.len() < limit {
        at_the_limit.push_str("not a key\n");
    }
    at_the_limit.truncate(limit);
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("at_the_limit"), &at_the_limit).unwrap();
    std::fs::write(
        directory.path().join("over_the_limit"),
        format!("{at_the_limit}\n"),
    )
    .unwrap();

    assert_eq!(keys_in(directory.path()), ["at_the_limit rsa"]);
}

#[test]
fn the_keys_are_sorted_by_the_names_of_their_files() {
    let directory = tempfile::tempdir().unwrap();
    for name in ["work", "id_rsa", "backup", "id_dsa", "id_rsa_2"] {
        key_file(directory.path(), name, RSA);
    }

    assert_eq!(
        keys_in(directory.path()),
        [
            "backup rsa",
            "id_dsa rsa",
            "id_rsa rsa",
            "id_rsa_2 rsa",
            "work rsa"
        ]
    );
}

#[test]
fn at_most_200_keys_are_listed_the_first_by_name() {
    assert_eq!(MAX_KEYS, 200);
    let directory = tempfile::tempdir().unwrap();
    for number in 0..205 {
        key_file(directory.path(), &format!("key_{number:03}"), RSA);
    }

    let keys = keys_in(directory.path());

    assert_eq!(keys.len(), 200);
    assert_eq!(keys[0], "key_000 rsa");
    assert_eq!(keys[199], "key_199 rsa");
}

#[test]
fn a_symbolic_link_to_a_key_is_followed_and_any_other_link_is_left_out() {
    let elsewhere = tempfile::tempdir().unwrap();
    key_file(elsewhere.path(), "real_key", RSA);
    let directory = tempfile::tempdir().unwrap();
    let link = |target: &Path, name: &str| {
        std::os::unix::fs::symlink(target, directory.path().join(name)).unwrap();
    };
    link(&elsewhere.path().join("real_key"), "linked_key");
    link(elsewhere.path(), "linked_directory");
    link(&elsewhere.path().join("nothing_here"), "dangling");

    assert_eq!(
        list_keys(directory.path()),
        [SshKey {
            path: directory
                .path()
                .join("linked_key")
                .to_str()
                .unwrap()
                .to_owned(),
            kind: "rsa".into(),
        }]
    );
}

#[test]
fn a_file_whose_name_is_not_utf8_is_left_out() {
    let directory = tempfile::tempdir().unwrap();
    let name = std::ffi::OsStr::from_bytes(b"id_\xff_rsa");
    std::fs::write(directory.path().join(name), format!("{RSA}\nnot a key\n")).unwrap();
    key_file(directory.path(), "id_rsa", RSA);

    assert_eq!(keys_in(directory.path()), ["id_rsa rsa"]);
}

#[test]
fn a_directory_that_is_missing_or_is_a_file_has_no_keys() {
    let directory = tempfile::tempdir().unwrap();
    key_file(directory.path(), "id_rsa", RSA);

    assert!(list_keys(&directory.path().join("missing")).is_empty());
    assert!(list_keys(&directory.path().join("id_rsa")).is_empty());
}

#[test]
fn nothing_of_what_is_in_a_key_is_returned() {
    let directory = tempfile::tempdir().unwrap();
    key_file(directory.path(), "id_rsa", RSA);
    key_file(directory.path(), "id_ecdsa", EC);
    key_file(directory.path(), "id_ed25519", OPENSSH);
    public_key_file(directory.path(), "id_ed25519", "ssh-ed25519");
    key_file(directory.path(), "id_alone", OPENSSH);
    key_file(directory.path(), "key.pem", PKCS8_ENCRYPTED);

    let keys = list_keys(directory.path());

    assert_eq!(keys.len(), 5);
    let returned = format!("{keys:?} {}", serde_json::to_string(&keys).unwrap());
    for content in ["not a key", "not-a-key", "BEGIN", "PRIVATE", "dev@example"] {
        assert!(!returned.contains(content), "{content:?} in {returned}");
    }
}

#[test]
fn a_file_that_holds_null_is_a_list_without_profiles() {
    // The Go version read `null` as no profiles and wrote it for a list it
    // never filled. An installation without profiles is nothing to refuse.
    for text in ["null", " null\n"] {
        let imported = import_go(text).expect("an empty list");
        assert_eq!(imported.profiles, []);
        assert_eq!(imported.skipped, []);
    }
}

// ------------------------------------------------- what a profile is for

#[test]
fn a_server_is_checked_with_the_search_for_agents_and_the_hooks_off() {
    let wished = SshProfile {
        purpose: Some(SshPurpose::Server),
        agent_host: true,
        hooks: true,
        hooks_check: true,
        ..good()
    };

    let checked = saved(&wished);

    assert_eq!(checked.purpose, Some(SshPurpose::Server));
    assert!(!checked.agent_host);
    assert!(!checked.hooks);
    assert!(!checked.hooks_check);
    // What is saved passes again unchanged: a stored server is read back.
    passes_unchanged(checked);
}

#[test]
fn an_agent_host_is_checked_with_the_search_for_agents_on() {
    for hooks in [false, true] {
        let wished = SshProfile {
            purpose: Some(SshPurpose::AgentHost),
            agent_host: false,
            hooks,
            ..good()
        };

        let checked = saved(&wished);

        assert!(checked.agent_host);
        assert_eq!(checked.hooks, hooks);
        passes_unchanged(checked);
    }
}

#[test]
fn a_profile_without_a_kind_keeps_its_switches_and_passes_the_check() {
    // Whether a new profile has to have a kind is for the store to say,
    // not for `check`: an old entry and an import have none.
    for (agent_host, hooks) in [(false, false), (true, false), (false, true), (true, true)] {
        passes_unchanged(SshProfile {
            purpose: None,
            agent_host,
            hooks,
            ..good()
        });
    }
}

#[test]
fn no_imported_profile_has_a_kind() {
    for more in [
        json!({}),
        json!({"agentHost": true}),
        json!({"agentHost": false}),
        json!({"purpose": "server"}),
    ] {
        assert_eq!(imported(entry_with(more.clone())).purpose, None, "{more}");
    }
}
