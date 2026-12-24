//! The JSON form of SSH profiles and of what is wrong with them. Clients
//! outside this repository rely on it, so a change here is a change of the
//! interface.

use mimir_proto::ssh::{
    SshAuth, SshField, SshFieldProblem, SshJump, SshKey, SshProblem, SshProfile, SshPurpose,
    SshShell, SSH_PORT,
};
use serde_json::{json, Value};

fn as_json<T: serde::Serialize>(message: &T) -> Value {
    serde_json::to_value(message).unwrap()
}

fn profile(value: Value) -> Result<SshProfile, serde_json::Error> {
    serde_json::from_value(value)
}

/// A profile that uses every field.
fn through_a_bastion() -> SshProfile {
    SshProfile {
        id: "3f2b8c1e-5a47-4d09-9e6b-0c1d2e3f4a5b".into(),
        name: "Build box".into(),
        host: "10.0.0.5".into(),
        port: 2222,
        user: "dev".into(),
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
        tmux: true,
        agent_host: true,
        layout_on_host: true,
        shell: SshShell::Own,
        shell_settings: "~/.bashrc".into(),
        clipboard_write: true,
        secret_source: Some("vault".into()),
        hooks: true,
        hooks_declined: true,
        hooks_check: false,
        purpose: Some(SshPurpose::AgentHost),
        hooks_record: Default::default(),
        agents: Default::default(),
        login: Default::default(),
        other_keys: None,
        approval_sets: Vec::new(),
        hooks_mode: Default::default(),
        bar_set: None,
    }
}

fn through_a_bastion_as_json() -> Value {
    json!({
        "id": "3f2b8c1e-5a47-4d09-9e6b-0c1d2e3f4a5b",
        "name": "Build box",
        "host": "10.0.0.5",
        "port": 2222,
        "user": "dev",
        "auth": "key",
        "key_path": "~/.ssh/id_ed25519",
        "jump": {
            "host": "bastion.example.com",
            "port": 22,
            "user": "jump",
            "auth": "agent",
            "key_path": "",
        },
        "tmux": true,
        "agent_host": true,
        "layout_on_host": true,
        "shell": "own",
        "shell_settings": "~/.bashrc",
        "clipboard_write": true,
        "secret_source": "vault",
        "hooks": true,
        "hooks_declined": true,
        "purpose": "agent_host",
    })
}

/// A profile as a new one starts, with the three fields a user fills in.
fn plain() -> SshProfile {
    SshProfile {
        name: "Build box".into(),
        host: "10.0.0.5".into(),
        user: "dev".into(),
        ..SshProfile::default()
    }
}

fn plain_as_json() -> Value {
    json!({
        "id": "",
        "name": "Build box",
        "host": "10.0.0.5",
        "port": 22,
        "user": "dev",
        "auth": "agent",
        "key_path": "",
        "jump": null,
        "tmux": true,
        "agent_host": false,
        "layout_on_host": false,
        "shell": "host",
        "shell_settings": "",
        "clipboard_write": false,
    })
}

#[test]
fn a_profile_with_a_jump_host_has_exactly_this_form() {
    assert_eq!(as_json(&through_a_bastion()), through_a_bastion_as_json());
    assert_eq!(
        profile(through_a_bastion_as_json()).unwrap(),
        through_a_bastion()
    );
}

#[test]
fn a_plain_profile_says_that_it_has_no_jump_host_and_names_no_source_of_secrets() {
    assert_eq!(as_json(&plain()), plain_as_json());
    assert_eq!(profile(plain_as_json()).unwrap(), plain());
}

#[test]
fn a_profile_survives_a_round_trip_as_a_line_of_json() {
    for message in [through_a_bastion(), plain()] {
        let text = serde_json::to_string(&message).unwrap();
        assert!(!text.contains('\n'), "{text}");
        assert_eq!(serde_json::from_str::<SshProfile>(&text).unwrap(), message);
    }
}

#[test]
fn a_new_profile_asks_the_agent_on_port_22_and_keeps_its_sessions_in_tmux() {
    assert_eq!(SSH_PORT, 22);
    assert_eq!(
        SshProfile::default(),
        SshProfile {
            id: String::new(),
            name: String::new(),
            host: String::new(),
            port: 22,
            user: String::new(),
            auth: SshAuth::Agent,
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
            purpose: None,
            hooks_record: Default::default(),
            agents: Default::default(),
            login: Default::default(),
            other_keys: None,
            approval_sets: Vec::new(),
            hooks_mode: Default::default(),
            bar_set: None,
        }
    );
}

#[test]
fn a_new_jump_host_asks_the_agent_on_port_22() {
    assert_eq!(
        SshJump::default(),
        SshJump {
            host: String::new(),
            port: 22,
            user: String::new(),
            auth: SshAuth::Agent,
            key_path: String::new(),
            slot: 1,
        }
    );
}

#[test]
fn the_agent_and_the_shell_of_the_host_are_what_nobody_has_to_choose() {
    assert_eq!(SshAuth::default(), SshAuth::Agent);
    assert_eq!(SshShell::default(), SshShell::Host);
}

#[test]
fn the_ways_to_log_in_and_the_shells_have_these_names() {
    assert_eq!(
        as_json(&[SshAuth::Password, SshAuth::Key, SshAuth::Agent]),
        json!(["password", "key", "agent"])
    );
    assert_eq!(
        as_json(&[SshShell::Host, SshShell::Clean, SshShell::Own]),
        json!(["host", "clean", "own"])
    );
}

#[test]
fn an_unknown_field_of_a_profile_is_refused() {
    let mut value = plain_as_json();
    value["proxy_command"] = json!("nc %h %p");

    assert!(profile(value).is_err());
}

#[test]
fn a_profile_has_no_place_for_a_password() {
    for field in ["password", "passphrase", "secret"] {
        let mut value = plain_as_json();
        value[field] = json!("invented");

        assert!(profile(value).is_err(), "{field}");
    }
}

#[test]
fn an_unknown_field_of_a_jump_host_is_refused() {
    let mut value = through_a_bastion_as_json();
    value["jump"]["password"] = json!("invented");

    assert!(profile(value).is_err());
}

#[test]
fn an_unknown_way_to_log_in_or_an_unknown_shell_is_refused() {
    let mut value = plain_as_json();
    value["auth"] = json!("none");
    assert!(profile(value).is_err());

    let mut value = plain_as_json();
    value["shell"] = json!("zsh");
    assert!(profile(value).is_err());

    let mut value = through_a_bastion_as_json();
    value["jump"]["auth"] = json!("Agent");
    assert!(profile(value).is_err());
}

#[test]
fn a_port_that_is_no_port_is_refused() {
    for port in [
        json!(65536),
        json!(-1),
        json!(22.5),
        json!("22"),
        json!(null),
    ] {
        let mut value = plain_as_json();
        value["port"] = port.clone();

        assert!(profile(value).is_err(), "{port}");
    }
}

#[test]
fn a_profile_with_a_field_left_out_is_refused() {
    for field in [
        "id",
        "name",
        "host",
        "port",
        "user",
        "auth",
        "key_path",
        "tmux",
        "agent_host",
        "layout_on_host",
        "shell",
        "shell_settings",
        "clipboard_write",
    ] {
        let mut value = plain_as_json();
        value.as_object_mut().unwrap().remove(field);

        assert!(profile(value).is_err(), "{field}");
    }
}

#[test]
fn the_jump_host_and_the_source_of_secrets_may_be_left_out_or_null() {
    let mut value = plain_as_json();
    value.as_object_mut().unwrap().remove("jump");
    assert_eq!(profile(value).unwrap(), plain());

    let mut value = plain_as_json();
    value["secret_source"] = json!(null);
    assert_eq!(profile(value).unwrap(), plain());
}

#[test]
fn a_problem_names_the_field_and_what_is_wrong_with_it() {
    let missing = SshFieldProblem {
        field: SshField::Host,
        problem: SshProblem::Missing,
    };
    let too_long = SshFieldProblem {
        field: SshField::Name,
        problem: SshProblem::TooLong { max: 200 },
    };
    let invalid = SshFieldProblem {
        field: SshField::Port,
        problem: SshProblem::Invalid,
    };

    assert_eq!(
        as_json(&missing),
        json!({"field": "host", "problem": "missing"})
    );
    assert_eq!(
        as_json(&too_long),
        json!({"field": "name", "problem": "too_long", "max": 200})
    );
    assert_eq!(
        as_json(&invalid),
        json!({"field": "port", "problem": "invalid"})
    );

    let read = |text: &str| serde_json::from_str::<SshFieldProblem>(text).unwrap();
    assert_eq!(read(r#"{"field":"host","problem":"missing"}"#), missing);
    assert_eq!(
        read(r#"{"field":"name","problem":"too_long","max":200}"#),
        too_long
    );
    assert_eq!(read(r#"{"field":"port","problem":"invalid"}"#), invalid);
}

#[test]
fn the_problems_of_a_profile_travel_as_a_list() {
    let problems = vec![
        SshFieldProblem {
            field: SshField::Host,
            problem: SshProblem::Missing,
        },
        SshFieldProblem {
            field: SshField::User,
            problem: SshProblem::TooLong { max: 128 },
        },
    ];

    let text = serde_json::to_string(&problems).unwrap();

    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!([
            {"field": "host", "problem": "missing"},
            {"field": "user", "problem": "too_long", "max": 128},
        ])
    );
    assert_eq!(
        serde_json::from_str::<Vec<SshFieldProblem>>(&text).unwrap(),
        problems
    );
}

#[test]
fn the_fields_have_these_names() {
    assert_eq!(
        as_json(&[
            SshField::Name,
            SshField::Host,
            SshField::Port,
            SshField::User,
            SshField::KeyPath,
            SshField::JumpHost,
            SshField::JumpPort,
            SshField::JumpUser,
            SshField::JumpKeyPath,
            SshField::ShellSettings,
        ]),
        json!([
            "name",
            "host",
            "port",
            "user",
            "key_path",
            "jump_host",
            "jump_port",
            "jump_user",
            "jump_key_path",
            "shell_settings",
        ])
    );
}

#[test]
fn a_problem_without_a_field_or_without_a_kind_is_refused() {
    for value in [
        json!({"field": "host"}),
        json!({"problem": "missing"}),
        json!({"field": "name", "problem": "too_long"}),
        json!({"field": "name", "problem": "too_long", "max": "many"}),
        json!({"field": "host", "problem": "wrong"}),
        json!({"field": "password", "problem": "missing"}),
    ] {
        let read: Result<SshFieldProblem, _> = serde_json::from_value(value.clone());

        assert!(read.is_err(), "{value}");
    }
}

#[test]
fn a_key_is_a_path_and_a_kind() {
    let key = SshKey {
        path: "/home/dev/.ssh/id_ed25519".into(),
        kind: "ed25519".into(),
    };

    assert_eq!(
        as_json(&key),
        json!({"path": "/home/dev/.ssh/id_ed25519", "kind": "ed25519"})
    );
    assert_eq!(
        serde_json::from_value::<SshKey>(as_json(&key)).unwrap(),
        key
    );

    let with_content: Result<SshKey, _> = serde_json::from_value(json!({
        "path": "/home/dev/.ssh/id_ed25519",
        "kind": "ed25519",
        "content": "not a key",
    }));
    assert!(with_content.is_err());
}

#[test]
fn the_label_of_a_profile_is_its_name() {
    assert_eq!(through_a_bastion().label(), "Build box");
}

#[test]
fn a_profile_without_a_name_is_called_by_user_and_host() {
    let nameless = SshProfile {
        name: String::new(),
        ..plain()
    };
    let blank = SshProfile {
        name: "  ".into(),
        ..plain()
    };

    assert_eq!(nameless.label(), "dev@10.0.0.5");
    assert_eq!(blank.label(), "dev@10.0.0.5");
}

#[test]
fn the_label_shows_a_port_other_than_22() {
    let nameless = SshProfile {
        name: String::new(),
        port: 2222,
        ..plain()
    };
    let named = SshProfile {
        port: 2222,
        ..plain()
    };

    assert_eq!(nameless.label(), "dev@10.0.0.5:2222");
    assert_eq!(named.label(), "Build box");
}

#[test]
fn the_label_puts_an_ipv6_address_in_brackets_before_a_port() {
    let nameless = SshProfile {
        name: String::new(),
        host: "fd00::5".into(),
        ..plain()
    };
    let on_another_port = SshProfile {
        port: 2222,
        ..nameless.clone()
    };

    assert_eq!(nameless.label(), "dev@fd00::5");
    assert_eq!(on_another_port.label(), "dev@[fd00::5]:2222");
}

#[test]
fn the_label_of_a_profile_without_a_user_is_the_host() {
    let unfinished = SshProfile {
        host: "10.0.0.5".into(),
        ..SshProfile::default()
    };

    assert_eq!(unfinished.label(), "10.0.0.5");
    assert_eq!(SshProfile::default().label(), "");
}

#[test]
fn a_connection_that_was_not_made_travels_as_fixed_words_and_a_checked_fingerprint() {
    use mimir_proto::ssh::{AuthMethod, ConnectFailure, HostKeyFingerprint, KeyFileProblem};
    use mimir_proto::{Event, PaneId};

    let refused = Event::PaneUnreached {
        pane: PaneId(3),
        failure: ConnectFailure::LoginRefused {
            methods: vec![AuthMethod::PublicKey, AuthMethod::KeyboardInteractive],
            way: SshAuth::Agent,
        },
    };
    assert_eq!(
        as_json(&refused),
        json!({
            "type": "pane_unreached",
            "pane": 3,
            "failure": {
                "kind": "login_refused",
                "methods": ["public_key", "keyboard_interactive"],
                "way": "agent"
            }
        })
    );
    assert_eq!(
        as_json(&ConnectFailure::KeyFile {
            problem: KeyFileProblem::TooOpen
        }),
        json!({"kind": "key_file", "problem": "too_open"})
    );
    assert_eq!(
        as_json(&ConnectFailure::ConnectionNotOurs),
        json!({"kind": "connection_not_ours"})
    );
    assert_eq!(
        as_json(&ConnectFailure::ConnectionNotProved),
        json!({"kind": "connection_not_proved"})
    );
    assert_eq!(
        as_json(&ConnectFailure::PortClosed),
        json!({"kind": "port_closed"})
    );

    let print = "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s";
    let changed = ConnectFailure::HostKeyChanged {
        fingerprint: HostKeyFingerprint::parse(print),
        told_by: mimir_proto::ssh::KeyToldBy::Handed,
        hop: None,
    };
    let wire = json!({"kind": "host_key_changed", "fingerprint": print, "told_by": "handed"});
    assert_eq!(as_json(&changed), wire);
    assert_eq!(
        serde_json::from_value::<ConnectFailure>(wire).unwrap(),
        changed
    );
    // A fingerprint of another form is refused on the way in.
    for bad in [
        "SHA256:short",
        "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s.",
        "rm -rf ~",
    ] {
        let read = serde_json::from_value::<ConnectFailure>(
            json!({"kind": "host_key_changed", "fingerprint": bad}),
        );
        assert!(read.is_err(), "{bad}");
    }
    assert_eq!(
        serde_json::from_value::<ConnectFailure>(
            json!({"kind": "host_key_changed", "fingerprint": null})
        )
        .unwrap(),
        ConnectFailure::HostKeyChanged {
            fingerprint: None,
            // Who does not say where it comes from has it from the terminal.
            told_by: mimir_proto::ssh::KeyToldBy::Terminal,
            hop: None,
        }
    );
}

// The known hosts and a host key that changed (`docs/SPEC.md`, "Seite
// 'Bekannte Hosts' und ein geänderter Host-Schlüssel").

#[test]
fn removing_an_old_host_key_names_the_pane_both_keys_and_what_was_typed() {
    use mimir_proto::ssh::{HostKeyFingerprint, KnownHostKey};
    use mimir_proto::{PaneId, Request, Response};
    let sent = "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s";
    let old = "SHA256:OEaftQOTYgiiV5C8cxFx/Fzjgx0qqRsd3x9irWGayPY";
    let print = |text: &str| HostKeyFingerprint::parse(text).unwrap();
    let wish = Request::RemoveHostKey {
        pane: PaneId(3),
        line: 7,
        old: print(old),
        sent: print(sent),
        typed: "Cvj3tD2s".into(),
    };
    let wire = json!({"type": "remove_host_key", "pane": 3, "line": 7, "old": old, "sent": sent,
                      "typed": "Cvj3tD2s"});
    assert_eq!(as_json(&wish), wire);
    assert_eq!(serde_json::from_value::<Request>(wire).unwrap(), wish);
    assert_eq!(wish.pane(), Some(PaneId(3)));
    assert_eq!(
        Request::ChangedHostKey { pane: PaneId(3) }.pane(),
        Some(PaneId(3))
    );
    assert_eq!(
        as_json(&Request::KnownHosts {}),
        json!({"type": "known_hosts"})
    );

    let told = Response::ChangedHostKey {
        host: "[10.0.0.5]:2222".into(),
        sent: print(sent),
        told_by: mimir_proto::ssh::KeyToldBy::Terminal,
        old: vec![KnownHostKey {
            file: "/k/known_hosts".into(),
            own: true,
            line: 7,
            names: Vec::new(),
            host: None,
            kind: "ssh-ed25519".into(),
            fingerprint: print(old),
        }],
        complete: true,
    };
    assert_eq!(
        as_json(&told),
        json!({"type": "changed_host_key", "host": "[10.0.0.5]:2222", "sent": sent,
               "told_by": "terminal",
               "old": [{"file": "/k/known_hosts", "own": true, "line": 7,
                        "kind": "ssh-ed25519", "fingerprint": old}],
               "complete": true})
    );
}

/// The question about where a profile without a seal that counts leads, the
/// user's yes, and the word that Mimir's file of known hosts is right.
#[test]
fn an_unconfirmed_way_and_its_answers_have_one_form() {
    use mimir_proto::ssh::{ConnectFailure, KnownHostsCheck, LastWay, UnconfirmedWay, WayHop};
    use mimir_proto::{PaneId, ProfileRestriction, Request};
    let hop = |user: &str, host: &str, port| WayHop {
        user: user.into(),
        host: host.into(),
        port,
    };
    let way = UnconfirmedWay {
        host: hop("dev", "build.example", 2222),
        jumps: vec![hop("", "::1", 22)],
        why: ProfileRestriction::VaultLocked,
        known_hosts: KnownHostsCheck::Differs,
        last: None,
        shell_settings: None,
        shell_diff: None,
    };
    let asked = ConnectFailure::UnconfirmedWay {
        way: Box::new(way.clone()),
    };
    let wire = json!({"kind": "unconfirmed_way", "way": {
        "host": {"user": "dev", "host": "build.example", "port": 2222},
        "jump": {"user": "", "host": "::1", "port": 22},
        "why": "vault_locked", "known_hosts": "differs"}});
    assert_eq!(serde_json::to_value(&asked).unwrap(), wire);
    assert_eq!(
        serde_json::from_value::<ConnectFailure>(wire).unwrap(),
        asked
    );
    assert_eq!(way.as_last_time(), None);
    // With what Mimir noted of the last time: the same host, no jump host.
    let noted = UnconfirmedWay {
        last: Some(LastWay {
            host: hop("dev", "build.example", 2222),
            jumps: Vec::new(),
            same_known_hosts: Some(true),
            same_settings: None,
            settings_made_otherwise: false,
        }),
        ..way
    };
    let wire = json!({
        "host": {"user": "dev", "host": "build.example", "port": 2222},
        "jump": {"user": "", "host": "::1", "port": 22},
        "why": "vault_locked", "known_hosts": "differs",
        "last": {"host": {"user": "dev", "host": "build.example", "port": 2222},
                 "same_known_hosts": true}});
    assert_eq!(serde_json::to_value(&noted).unwrap(), wire);
    assert_eq!(
        serde_json::from_value::<UnconfirmedWay>(wire).unwrap(),
        noted
    );
    assert_eq!(noted.as_last_time(), Some(false));
    // The same names, and what the settings make of them (finding R31 of
    // the seventh review).
    for (same_settings, as_last_time) in [(None, true), (Some(true), true), (Some(false), false)] {
        let mut way = noted.clone();
        way.jumps = Vec::new();
        if let Some(last) = &mut way.last {
            last.same_settings = same_settings;
        }
        assert_eq!(way.names_as_last_time(), Some(true));
        assert_eq!(way.as_last_time(), Some(as_last_time), "{same_settings:?}");
    }
    // After an update of Mimir or ssh nothing is known of the settings
    // (review of the patch, S9): still not "as last time", and said on the
    // wire only then.
    let mut updated = noted.clone();
    updated.jumps = Vec::new();
    if let Some(last) = &mut updated.last {
        last.same_settings = Some(false);
        last.settings_made_otherwise = true;
    }
    assert_eq!(updated.as_last_time(), Some(false));
    let wire = serde_json::to_value(&updated).unwrap();
    assert_eq!(wire["last"]["settings_made_otherwise"], json!(true));
    assert_eq!(
        serde_json::from_value::<UnconfirmedWay>(wire).unwrap(),
        updated
    );
    assert!(serde_json::to_value(&noted).unwrap()["last"]
        .get("settings_made_otherwise")
        .is_none());
    assert_eq!(hop("dev", "h", 22).to_string(), "dev@h:22");
    assert_eq!(hop("", "::1", 22).to_string(), "[::1]:22");

    let yes = Request::ConnectUnconfirmed {
        pane: PaneId(3),
        test: true,
        columns: 80,
        rows: 24,
    };
    assert_eq!(
        serde_json::to_value(&yes).unwrap(),
        json!({"type": "connect_unconfirmed", "pane": 3, "test": true,
               "columns": 80, "rows": 24})
    );
    // An isolated pane keeps it from whoever may not see the pane.
    assert_eq!(yes.pane(), Some(PaneId(3)));
    let right = Request::ConfirmKnownHosts {
        digest: "ab".into(),
    };
    assert_eq!(
        serde_json::to_value(&right).unwrap(),
        json!({"type": "confirm_known_hosts", "digest": "ab"})
    );
    assert_eq!(right.pane(), None);
}

#[test]
fn only_the_end_of_a_fingerprint_confirms_it() {
    use mimir_proto::ssh::HostKeyFingerprint;
    let text = "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s";
    let print = HostKeyFingerprint::parse(text).unwrap();
    for right in ["Cvj3tD2s", "  Cvj3tD2s ", "zCvj3tD2s", text] {
        assert!(print.is_confirmed_by(right), "{right:?}");
    }
    for wrong in ["", "vj3tD2s", "cvj3td2s", "SHA256:uNiVztks", "Cvj3tD2s."] {
        assert!(!print.is_confirmed_by(wrong), "{wrong:?}");
    }
}

// What a profile is for (`docs/SPEC.md`, "SSH und Persistenz", "Wofür ein
// Profil ist").

#[test]
fn what_a_profile_is_for_has_these_words_and_survives_a_round_trip() {
    assert_eq!(as_json(&SshPurpose::AgentHost), json!("agent_host"));
    assert_eq!(as_json(&SshPurpose::Server), json!("server"));
    for purpose in [SshPurpose::AgentHost, SshPurpose::Server] {
        let message = SshProfile {
            purpose: Some(purpose),
            ..plain()
        };
        let mut expected = plain_as_json();
        expected["purpose"] = as_json(&purpose);
        assert_eq!(as_json(&message), expected);
        let text = serde_json::to_string(&message).unwrap();
        assert_eq!(serde_json::from_str::<SshProfile>(&text).unwrap(), message);
    }
}

#[test]
fn an_entry_from_before_the_kinds_reads_as_not_chosen_and_is_written_as_before() {
    // `plain_as_json` has no field `purpose`: every entry saved before
    // the kinds existed, and every one taken over from the Go version.
    let old = profile(plain_as_json()).unwrap();
    assert_eq!(old.purpose, None);
    assert!(!as_json(&old).as_object().unwrap().contains_key("purpose"));
    // `null` is the same as left out.
    let mut with_null = plain_as_json();
    with_null["purpose"] = Value::Null;
    assert_eq!(profile(with_null).unwrap().purpose, None);
}

#[test]
fn an_unknown_kind_of_profile_is_refused() {
    for word in [
        json!("agent"),
        json!("Server"),
        json!(""),
        json!(1),
        json!(true),
    ] {
        let mut value = plain_as_json();
        value["purpose"] = word.clone();
        assert!(profile(value).is_err(), "{word}");
    }
}

#[test]
fn a_new_profile_has_no_kind_until_the_user_chooses_one() {
    assert_eq!(SshProfile::default().purpose, None);
    assert!(!SshProfile::default().is_server());
}

#[test]
fn a_server_never_looks_for_agents_nor_reports_hooks_and_an_agent_host_looks() {
    let server = SshProfile {
        purpose: Some(SshPurpose::Server),
        agent_host: true,
        hooks: true,
        hooks_check: true,
        ..plain()
    };
    assert!(server.is_server());
    assert!(!server.looks_for_agents());
    assert!(!server.reports_hooks());
    // A server checks nothing either: it has no hooks.
    assert!(!server.checks_tool_calls());
    let agent_host = SshProfile {
        purpose: Some(SshPurpose::AgentHost),
        agent_host: false,
        hooks: true,
        hooks_check: true,
        ..plain()
    };
    assert!(!agent_host.is_server());
    assert!(agent_host.looks_for_agents());
    assert!(agent_host.reports_hooks());
    assert!(agent_host.checks_tool_calls());
    // Not chosen: as the switches stand, as before.
    for (agents, hooks) in [(false, false), (true, false), (false, true), (true, true)] {
        let open = SshProfile {
            agent_host: agents,
            hooks,
            ..plain()
        };
        assert_eq!(open.looks_for_agents(), agents);
        assert_eq!(open.reports_hooks(), hooks);
    }
}

#[test]
fn the_field_of_the_kind_is_named_purpose() {
    assert_eq!(as_json(&SshField::Purpose), json!("purpose"));
    let problem = SshFieldProblem {
        field: SshField::Purpose,
        problem: SshProblem::Missing,
    };
    assert_eq!(
        as_json(&problem),
        json!({"field": "purpose", "problem": "missing"})
    );
}

/// Chains of jump hosts: one hop is written as it always was, so that the
/// seal of a profile stands, and several as a list. Fails if a chain had a
/// second form (`as_chain`): what is sealed in one could be read in another.
#[test]
fn a_chain_has_one_form_for_each_length() {
    let hop = |host: &str, slot| SshJump {
        host: host.to_owned(),
        slot,
        ..SshJump::default()
    };
    let with = |jumps| SshProfile {
        jumps,
        ..SshProfile::default()
    };
    let wire = |slot: Option<u8>, host: &str| {
        let mut wire = json!({"host": host, "port": 22, "user": "", "auth": "agent",
                              "key_path": ""});
        if let Some(slot) = slot {
            wire["slot"] = json!(slot);
        }
        wire
    };
    for (profile, expected) in [
        (with(Vec::new()), json!(null)),
        (with(vec![hop("a", 1)]), wire(None, "a")),
        (
            with(vec![hop("b", 2), hop("a", 1)]),
            json!([wire(Some(2), "b"), wire(None, "a")]),
        ),
    ] {
        let value = as_json(&profile);
        assert_eq!(value["jump"], expected);
        assert_eq!(
            serde_json::from_value::<SshProfile>(value).unwrap(),
            profile
        );
    }
    for wrong in [
        json!([]),
        json!([wire(None, "a")]),
        json!("a"),
        json!([wire(None, "a"), {"host": "b"}]),
    ] {
        let mut value = as_json(&with(Vec::new()));
        value["jump"] = wrong.clone();
        assert!(
            serde_json::from_value::<SshProfile>(value).is_err(),
            "{wrong}"
        );
    }
}
