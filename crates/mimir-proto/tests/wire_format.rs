//! The JSON form of the messages. Clients outside this repository rely on
//! it, so a change here is a change of the interface.

use mimir_proto::{
    ControlRequest, ControlResponse, ErrorCode, Event, Exit, HostCapabilities, KeptSecret, PaneId,
    ReadScope, Request, Response, SecretSlot, SecretText, UiRequest, UiResponse, VaultStatus,
};
use serde_json::{json, Value};

fn request(value: Value) -> Request {
    serde_json::from_value(value).expect("a valid request")
}

fn as_json<T: serde::Serialize>(message: &T) -> Value {
    serde_json::to_value(message).unwrap()
}

#[test]
fn open_pane_needs_only_a_size() {
    assert_eq!(
        request(json!({"type": "open_pane", "columns": 80, "rows": 24})),
        Request::OpenPane {
            command: None,
            directory: None,
            session: None,
            columns: 80,
            rows: 24,
        }
    );
}

#[test]
fn open_pane_takes_a_command_and_a_directory() {
    assert_eq!(
        request(json!({
            "type": "open_pane",
            "command": ["/bin/sh", "-c", "true"],
            "directory": "/tmp",
            "columns": 100,
            "rows": 30,
        })),
        Request::OpenPane {
            command: Some(vec!["/bin/sh".into(), "-c".into(), "true".into()]),
            directory: Some("/tmp".into()),
            session: None,
            columns: 100,
            rows: 30,
        }
    );
}

#[test]
fn the_other_requests() {
    assert_eq!(
        request(json!({"type": "input", "pane": 3, "bytes": [108, 115, 13]})),
        Request::Input {
            pane: PaneId(3),
            bytes: b"ls\r".to_vec(),
        }
    );
    assert_eq!(
        request(json!({"type": "paste", "pane": 3, "text": "a\nb"})),
        Request::Paste {
            pane: PaneId(3),
            text: "a\nb".into(),
            confirmed: false,
        }
    );
    assert_eq!(
        request(json!({"type": "paste", "pane": 3, "text": "a\nb", "confirmed": true})),
        Request::Paste {
            pane: PaneId(3),
            text: "a\nb".into(),
            confirmed: true,
        }
    );
    assert_eq!(
        request(json!({"type": "resize", "pane": 3, "columns": 120, "rows": 40})),
        Request::Resize {
            pane: PaneId(3),
            columns: 120,
            rows: 40,
            cell_width: 0,
            cell_height: 0,
        }
    );
    assert_eq!(
        request(json!({"type": "read_pane", "pane": 3, "scope": "screen"})),
        Request::ReadPane {
            pane: PaneId(3),
            scope: ReadScope::Screen,
        }
    );
    assert_eq!(
        request(json!({"type": "read_pane", "pane": 3, "scope": "all"})),
        Request::ReadPane {
            pane: PaneId(3),
            scope: ReadScope::All,
        }
    );
    assert_eq!(
        request(json!({"type": "close_pane", "pane": 3})),
        Request::ClosePane { pane: PaneId(3) }
    );
}

#[test]
fn an_unknown_request_or_field_is_refused() {
    let unknown_type: Result<Request, _> =
        serde_json::from_value(json!({"type": "format_disk", "pane": 1}));
    assert!(unknown_type.is_err());

    let unknown_field: Result<Request, _> =
        serde_json::from_value(json!({"type": "close_pane", "pane": 1, "force": true}));
    assert!(unknown_field.is_err());

    let negative: Result<Request, _> =
        serde_json::from_value(json!({"type": "close_pane", "pane": -1}));
    assert!(negative.is_err());
}

#[test]
fn responses() {
    assert_eq!(
        as_json(&Response::PaneOpened { pane: PaneId(7) }),
        json!({"type": "pane_opened", "pane": 7})
    );
    assert_eq!(as_json(&Response::Done), json!({"type": "done"}));
    assert_eq!(
        as_json(&Response::PasteNeedsConfirmation),
        json!({"type": "paste_needs_confirmation"})
    );
    assert_eq!(
        as_json(&Response::PaneContent {
            text: "a\nb".into(),
            columns: 80,
            rows: 24,
        }),
        json!({"type": "pane_content", "text": "a\nb", "columns": 80, "rows": 24})
    );
    assert_eq!(
        as_json(&Response::Error {
            code: mimir_proto::ErrorCode::UnknownPane,
            message: "no pane 9".into(),
        }),
        json!({"type": "error", "code": "unknown_pane", "message": "no pane 9"})
    );
}

#[test]
fn events() {
    assert_eq!(
        as_json(&Event::PaneOpened {
            pane: PaneId(1),
            columns: 80,
            rows: 24,
        }),
        json!({"type": "pane_opened", "pane": 1, "columns": 80, "rows": 24})
    );
    assert_eq!(
        as_json(&Event::Output {
            pane: PaneId(1),
            bytes: b"hi".to_vec(),
        }),
        json!({"type": "output", "pane": 1, "bytes": [104, 105]})
    );
    assert_eq!(
        as_json(&Event::Resized {
            pane: PaneId(1),
            columns: 100,
            rows: 30,
        }),
        json!({"type": "resized", "pane": 1, "columns": 100, "rows": 30})
    );
    assert_eq!(
        as_json(&Event::Title {
            pane: PaneId(1),
            title: Some("vim".into()),
        }),
        json!({"type": "title", "pane": 1, "title": "vim"})
    );
    assert_eq!(
        as_json(&Event::Bell { pane: PaneId(1) }),
        json!({"type": "bell", "pane": 1})
    );
    assert_eq!(
        as_json(&Event::PaneExited {
            pane: PaneId(1),
            exit: Exit::Code(0),
        }),
        json!({"type": "pane_exited", "pane": 1, "exit": {"code": 0}})
    );
    assert_eq!(
        as_json(&Event::PaneExited {
            pane: PaneId(1),
            exit: Exit::Signal(9),
        }),
        json!({"type": "pane_exited", "pane": 1, "exit": {"signal": 9}})
    );
    assert_eq!(
        as_json(&Event::PaneExited {
            pane: PaneId(1),
            exit: Exit::Unknown,
        }),
        json!({"type": "pane_exited", "pane": 1, "exit": "unknown"})
    );
    assert_eq!(
        as_json(&Event::PaneExited {
            pane: PaneId(1),
            exit: Exit::Lost,
        }),
        json!({"type": "pane_exited", "pane": 1, "exit": "lost"})
    );
    assert_eq!(
        as_json(&Event::PaneKept {
            pane: PaneId(1),
            session: Some("mimir-0123abcd-0123456789ab".to_owned()),
            resumed: true,
        }),
        json!({
            "type": "pane_kept",
            "pane": 1,
            "session": "mimir-0123abcd-0123456789ab",
            "resumed": true
        })
    );
    assert_eq!(
        as_json(&Event::PaneKept {
            pane: PaneId(1),
            session: None,
            resumed: false,
        }),
        json!({"type": "pane_kept", "pane": 1, "session": null, "resumed": false})
    );
    assert_eq!(
        as_json(&Request::ListHostSessions {}),
        json!({"type": "list_host_sessions"})
    );
    assert_eq!(
        as_json(&Request::ImportGoProfiles {}),
        json!({"type": "import_go_profiles"})
    );
    assert_eq!(
        as_json(&Response::ProfilesImported {
            added: 2,
            known: 1,
            skipped: 0,
        }),
        json!({"type": "profiles_imported", "added": 2, "known": 1, "skipped": 0})
    );
    assert_eq!(
        as_json(&Request::ListSessionsOnHost {
            profile: "0123456789abcdef0123456789abcdef".to_owned(),
        }),
        json!({
            "type": "list_sessions_on_host",
            "profile": "0123456789abcdef0123456789abcdef"
        })
    );
    assert_eq!(
        as_json(&Request::EndHostSession {
            profile: "0123456789abcdef0123456789abcdef".to_owned(),
            session: "mimir-01234567-0123456789ab".to_owned(),
        }),
        json!({
            "type": "end_host_session",
            "profile": "0123456789abcdef0123456789abcdef",
            "session": "mimir-01234567-0123456789ab"
        })
    );
    assert_eq!(
        as_json(&Response::SessionsOnHost {
            connected: true,
            sessions: vec!["mimir-01234567-0123456789ab".to_owned()],
        }),
        json!({
            "type": "sessions_on_host",
            "connected": true,
            "sessions": ["mimir-01234567-0123456789ab"]
        })
    );
    // A pane that takes up a session names it; a new one does not.
    assert_eq!(
        as_json(&Request::OpenSshPane {
            profile: "0123456789abcdef0123456789abcdef".to_owned(),
            session: Some("mimir-01234567-0123456789ab".to_owned()),
            columns: 80,
            rows: 24,
        }),
        json!({
            "type": "open_ssh_pane",
            "profile": "0123456789abcdef0123456789abcdef",
            "session": "mimir-01234567-0123456789ab",
            "columns": 80,
            "rows": 24
        })
    );
    assert_eq!(
        serde_json::from_value::<Request>(json!({
            "type": "open_ssh_pane",
            "profile": "0123456789abcdef0123456789abcdef",
            "columns": 80,
            "rows": 24
        }))
        .unwrap(),
        Request::OpenSshPane {
            profile: "0123456789abcdef0123456789abcdef".to_owned(),
            session: None,
            columns: 80,
            rows: 24,
        }
    );
    assert_eq!(
        as_json(&Response::HostSessions {
            sessions: vec![mimir_proto::HostSession {
                profile: "0123456789abcdef0123456789abcdef".to_owned(),
                session: "mimir-01234567-0123456789ab".to_owned(),
            }]
        }),
        json!({
            "type": "host_sessions",
            "sessions": [{
                "profile": "0123456789abcdef0123456789abcdef",
                "session": "mimir-01234567-0123456789ab"
            }]
        })
    );
    assert_eq!(
        as_json(&Event::PaneClosed { pane: PaneId(1) }),
        json!({"type": "pane_closed", "pane": 1})
    );
}

#[test]
fn every_message_survives_a_round_trip() {
    let requests = [
        Request::OpenPane {
            command: Some(vec!["sh".into()]),
            directory: None,
            session: Some("pane-1".into()),
            columns: 80,
            rows: 24,
        },
        Request::Input {
            pane: PaneId(1),
            bytes: vec![0, 27, 255],
        },
    ];
    for message in requests {
        let text = serde_json::to_string(&message).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), message);
    }
    let response = Response::PaneContent {
        text: "ä\n✓".into(),
        columns: 2,
        rows: 2,
    };
    let text = serde_json::to_string(&response).unwrap();
    assert_eq!(serde_json::from_str::<Response>(&text).unwrap(), response);
}

#[test]
fn the_panes_can_be_listed() {
    assert_eq!(
        request(json!({"type": "list_panes"})),
        Request::ListPanes {}
    );
    let extra: Result<Request, _> =
        serde_json::from_value(json!({"type": "list_panes", "all": true}));
    assert!(extra.is_err());
    assert_eq!(
        as_json(&Response::Panes {
            panes: vec![PaneId(1), PaneId(4)]
        }),
        json!({"type": "panes", "panes": [1, 4]})
    );
}

fn control(value: Value) -> ControlRequest {
    serde_json::from_value(value).expect("a valid control request")
}

#[test]
fn the_test_interface_takes_requests_for_the_core_and_for_the_window() {
    assert_eq!(
        control(json!({"type": "close_pane", "pane": 2})),
        ControlRequest::Core(Request::ClosePane { pane: PaneId(2) })
    );
    assert_eq!(
        control(json!({"type": "window_info"})),
        ControlRequest::Ui(UiRequest::WindowInfo {})
    );
    assert_eq!(
        control(json!({"type": "resize_window", "width": 800, "height": 600})),
        ControlRequest::Ui(UiRequest::ResizeWindow {
            width: 800,
            height: 600
        })
    );
    assert_eq!(
        control(json!({"type": "pane_geometry", "pane": 2})),
        ControlRequest::Ui(UiRequest::PaneGeometry { pane: PaneId(2) })
    );
    assert_eq!(
        control(json!({"type": "read_clipboard"})),
        ControlRequest::Ui(UiRequest::ReadClipboard { primary: false })
    );
    assert_eq!(
        control(json!({"type": "read_clipboard", "primary": true})),
        ControlRequest::Ui(UiRequest::ReadClipboard { primary: true })
    );
    let unknown: Result<ControlRequest, _> = serde_json::from_value(json!({"type": "reboot"}));
    assert!(unknown.is_err());
    let extra: Result<ControlRequest, _> =
        serde_json::from_value(json!({"type": "window_info", "force": true}));
    assert!(extra.is_err());
}

#[test]
fn the_answers_of_the_window() {
    assert_eq!(
        as_json(&ControlResponse::Ui(UiResponse::Window {
            x: 0.,
            y: 0.,
            width: 1000.,
            height: 650.,
            scale: 1.,
        })),
        json!({"type": "window", "x": 0.0, "y": 0.0, "width": 1000.0, "height": 650.0, "scale": 1.0})
    );
    assert_eq!(
        as_json(&ControlResponse::Ui(UiResponse::PaneGeometry {
            x: 0.,
            y: 22.,
            cell_width: 8.5,
            line_height: 18.,
            columns: 80,
            rows: 24,
            display_offset: 0,
            history: 120,
        })),
        json!({
            "type": "pane_geometry", "x": 0.0, "y": 22.0, "cell_width": 8.5, "line_height": 18.0,
            "columns": 80, "rows": 24, "display_offset": 0, "history": 120,
        })
    );
    assert_eq!(
        as_json(&ControlResponse::Ui(UiResponse::Clipboard {
            text: Some("copied".into())
        })),
        json!({"type": "clipboard", "text": "copied"})
    );
    assert_eq!(
        as_json(&ControlResponse::Ui(UiResponse::Clipboard { text: None })),
        json!({"type": "clipboard", "text": null})
    );
    // Answers of the core look the same on this interface as anywhere.
    assert_eq!(
        as_json(&ControlResponse::Core(Response::Done)),
        json!({"type": "done"})
    );
}

#[test]
fn a_pane_can_be_opened_in_a_tmux_session() {
    assert_eq!(
        request(json!({"type": "open_pane", "session": "pane-3", "columns": 80, "rows": 24})),
        Request::OpenPane {
            command: None,
            directory: None,
            session: Some("pane-3".into()),
            columns: 80,
            rows: 24,
        }
    );
}

#[test]
fn the_tmux_sessions_can_be_listed() {
    assert_eq!(
        request(json!({"type": "list_sessions"})),
        Request::ListSessions {}
    );
    assert_eq!(
        as_json(&Response::Sessions {
            sessions: vec!["pane-1".into(), "pane-2".into()]
        }),
        json!({"type": "sessions", "sessions": ["pane-1", "pane-2"]})
    );
}

#[test]
fn the_question_about_the_host_and_its_answer() {
    let request = Request::Host {};
    assert_eq!(
        serde_json::to_string(&request).unwrap(),
        r#"{"type":"host"}"#
    );
    assert_eq!(
        serde_json::from_str::<Request>(r#"{"type":"host"}"#).unwrap(),
        request
    );
    assert!(serde_json::from_str::<Request>(r#"{"type":"host","more":1}"#).is_err());

    let response = Response::Host {
        name: "pi5".into(),
        capabilities: HostCapabilities {
            resume: true,
            hooks: false,
            read_files: false,
            upload: false,
            run: false,
        },
    };
    let json = r#"{"type":"host","name":"pi5","capabilities":{"resume":true,"hooks":false,"read_files":false,"upload":false,"run":false}}"#;
    assert_eq!(serde_json::to_string(&response).unwrap(), json);
    assert_eq!(serde_json::from_str::<Response>(json).unwrap(), response);
}

#[test]
fn the_requests_about_ssh_profiles_and_their_answers() {
    use mimir_proto::ssh::{SshField, SshFieldProblem, SshKey, SshProblem};

    for (request, json) in [
        (Request::ListProfiles {}, r#"{"type":"list_profiles"}"#),
        (Request::ListKeys {}, r#"{"type":"list_keys"}"#),
        (
            Request::DeleteProfile { id: "ab".into() },
            r#"{"type":"delete_profile","id":"ab"}"#,
        ),
    ] {
        assert_eq!(serde_json::to_string(&request).unwrap(), json);
        assert_eq!(serde_json::from_str::<Request>(json).unwrap(), request);
    }
    let save = Request::SaveProfile {
        profile: Box::default(),
    };
    let json = serde_json::to_value(&save).unwrap();
    assert_eq!(json["type"], "save_profile");
    assert_eq!(json["profile"]["port"], 22);
    assert_eq!(serde_json::from_value::<Request>(json).unwrap(), save);
    assert!(serde_json::from_str::<Request>(r#"{"type":"list_profiles","more":1}"#).is_err());

    let refused = Response::ProfileRefused {
        problems: vec![SshFieldProblem {
            field: SshField::Host,
            problem: SshProblem::Missing,
        }],
    };
    let json = r#"{"type":"profile_refused","problems":[{"field":"host","problem":"missing"}]}"#;
    assert_eq!(serde_json::to_string(&refused).unwrap(), json);
    assert_eq!(serde_json::from_str::<Response>(json).unwrap(), refused);

    let keys = Response::Keys {
        keys: vec![SshKey {
            path: "/home/dev/.ssh/id_ed25519".into(),
            kind: "ed25519".into(),
        }],
    };
    let json = r#"{"type":"keys","keys":[{"path":"/home/dev/.ssh/id_ed25519","kind":"ed25519"}]}"#;
    assert_eq!(serde_json::to_string(&keys).unwrap(), json);

    let listed = Response::Profiles {
        profiles: vec![],
        damaged: 2,
    };
    assert_eq!(
        serde_json::to_string(&listed).unwrap(),
        r#"{"type":"profiles","profiles":[],"damaged":2}"#
    );
    let error = Response::Error {
        code: ErrorCode::Unavailable,
        message: "no place".into(),
    };
    assert_eq!(
        serde_json::to_string(&error).unwrap(),
        r#"{"type":"error","code":"unavailable","message":"no place"}"#
    );
}

#[test]
fn the_test_request_that_switches_ai_access() {
    let request = ControlRequest::Ui(UiRequest::SetAiAccess {
        enabled: true,
        read: true,
        navigate: true,
        write: false,
        run: false,
    });
    let json = r#"{"type":"set_ai_access","enabled":true,"read":true,"navigate":true,"write":false,"run":false}"#;
    assert_eq!(serde_json::to_string(&request).unwrap(), json);
    assert_eq!(
        serde_json::from_str::<ControlRequest>(json).unwrap(),
        request
    );
    // Every switch has to be named: none is on by leaving it out.
    assert!(
        serde_json::from_str::<ControlRequest>(r#"{"type":"set_ai_access","enabled":true}"#)
            .is_err()
    );
}

#[test]
fn a_request_says_which_pane_it_touches() {
    let pane = PaneId(7);
    let touching = [
        Request::ClosePane { pane },
        Request::Input {
            pane,
            bytes: vec![b'x'],
        },
        Request::Paste {
            pane,
            text: "x".into(),
            confirmed: false,
        },
        Request::Resize {
            pane,
            columns: 80,
            rows: 24,
            cell_width: 8,
            cell_height: 16,
        },
        Request::ReadPane {
            pane,
            scope: ReadScope::Screen,
        },
    ];
    for request in touching {
        assert_eq!(request.pane(), Some(pane), "{request:?}");
    }
    for request in [
        Request::ListPanes {},
        Request::ListSessions {},
        Request::Host {},
        Request::ListProfiles {},
    ] {
        assert_eq!(request.pane(), None, "{request:?}");
    }
}

#[test]
fn the_requests_about_the_vault_and_their_answers() {
    // No secret in this test is anyone's.
    let typed = || SecretText::new("not-a-real-secret".to_owned());
    assert_eq!(as_json(&Request::Vault {}), json!({"type": "vault"}));
    assert_eq!(
        as_json(&Request::SetUpVault { master: typed() }),
        json!({"type": "set_up_vault", "master": "not-a-real-secret"})
    );
    assert_eq!(
        as_json(&Request::UnlockVault { master: typed() }),
        json!({"type": "unlock_vault", "master": "not-a-real-secret"})
    );
    assert_eq!(
        as_json(&Request::LockVault {}),
        json!({"type": "lock_vault"})
    );
    assert_eq!(
        as_json(&Request::StoreSecret {
            profile: "0123456789abcdef0123456789abcdef".to_owned(),
            slot: SecretSlot::Jump,
            secret: typed(),
        }),
        json!({
            "type": "store_secret",
            "profile": "0123456789abcdef0123456789abcdef",
            "slot": "jump",
            "secret": "not-a-real-secret",
        })
    );
    assert_eq!(
        as_json(&Request::ForgetSecret {
            profile: "0123456789abcdef0123456789abcdef".to_owned(),
            slot: SecretSlot::Login,
        }),
        json!({
            "type": "forget_secret",
            "profile": "0123456789abcdef0123456789abcdef",
            "slot": "login",
        })
    );
    // The answer names what is kept, never a secret.
    assert_eq!(
        as_json(&Response::Vault {
            status: VaultStatus::Locked,
            kept: vec![KeptSecret {
                profile: "0123456789abcdef0123456789abcdef".to_owned(),
                slot: SecretSlot::Login,
            }],
        }),
        json!({
            "type": "vault",
            "status": "locked",
            "kept": [{"profile": "0123456789abcdef0123456789abcdef", "slot": "login"}],
        })
    );
    for (status, name) in [
        (VaultStatus::NotSetUp, "not_set_up"),
        (VaultStatus::Locked, "locked"),
        (VaultStatus::Unlocked, "unlocked"),
        (VaultStatus::Unavailable, "unavailable"),
    ] {
        assert_eq!(as_json(&status), json!(name));
    }
    assert_eq!(as_json(&ErrorCode::Locked), json!("locked"));
    assert_eq!(as_json(&ErrorCode::WrongSecret), json!("wrong_secret"));
    // A request with a secret is read back as it was sent.
    let sent = Request::StoreSecret {
        profile: "0123456789abcdef0123456789abcdef".to_owned(),
        slot: SecretSlot::Login,
        secret: typed(),
    };
    let read: Request = serde_json::from_value(as_json(&sent)).unwrap();
    assert_eq!(read, sent);
    // A request about the vault touches no pane.
    assert_eq!(sent.pane(), None);
}

#[test]
fn an_ai_client_has_no_tool_that_touches_the_vault() {
    use mimir_proto::control::Tool;
    // None of the tools is about secrets ...
    for name in Tool::NAMES {
        assert!(
            !name.contains("secret") && !name.contains("vault"),
            "{name}"
        );
    }
    // ... and what the window may ask the core is not a tool call.
    for call in [
        json!({"type": "vault"}),
        json!({"type": "set_up_vault", "master": "not-a-real-secret"}),
        json!({"type": "unlock_vault", "master": "not-a-real-secret"}),
        json!({"type": "lock_vault"}),
        json!({
            "type": "store_secret",
            "profile": "0123456789abcdef0123456789abcdef",
            "slot": "login",
            "secret": "not-a-real-secret",
        }),
        json!({
            "type": "forget_secret",
            "profile": "0123456789abcdef0123456789abcdef",
            "slot": "login",
        }),
    ] {
        assert!(
            serde_json::from_value::<Tool>(call.clone()).is_err(),
            "{call}"
        );
    }
}
