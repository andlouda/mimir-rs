//! The JSON form of the messages. Clients outside this repository rely on
//! it, so a change here is a change of the interface.

use mimir_proto::{
    AgentShown, ControlRequest, ControlResponse, ErrorCode, Event, Exit, HostCapabilities,
    KeptSecret, PaneId, PaneShown, ReadScope, Request, Response, SecretSlot, SecretText,
    SidebarLine, SidebarPane, TestPage, UiRequest, UiResponse, VaultStatus,
};
use serde_json::{json, Value};

// One realistic call of every tool, shared with the sweeps of the core and
// the window.
#[path = "../../mimir-core/tests/support/tool_sweep.rs"]
mod tool_sweep;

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
    // Text a client writes that may go in only as pasted text (owner's
    // decision D5, 23 December 2026).
    assert_eq!(
        request(json!({"type": "paste_as_text", "pane": 3, "text": "yes"})),
        Request::PasteAsText {
            pane: PaneId(3),
            text: "yes".into(),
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
            lines: None,
            since: None,
        }
    );
    assert_eq!(
        request(json!({"type": "read_pane", "pane": 3, "scope": "all"})),
        Request::ReadPane {
            pane: PaneId(3),
            scope: ReadScope::All,
            lines: None,
            since: None,
        }
    );
    // Only the last lines, after a marker.
    assert_eq!(
        request(json!({"type": "read_pane", "pane": 3, "scope": "all", "lines": 50, "since": 9})),
        Request::ReadPane {
            pane: PaneId(3),
            scope: ReadScope::All,
            lines: Some(50),
            since: Some(9),
        }
    );
    assert_eq!(
        request(json!({"type": "close_pane", "pane": 3})),
        Request::ClosePane { pane: PaneId(3) }
    );
}

#[test]
fn detach_pane_names_its_pane_and_nothing_else() {
    assert_eq!(
        request(json!({"type": "detach_pane", "pane": 3})),
        Request::DetachPane { pane: PaneId(3) }
    );
    assert_eq!(
        Request::DetachPane { pane: PaneId(3) }.pane(),
        Some(PaneId(3))
    );
    let more: Result<Request, _> =
        serde_json::from_value(json!({"type": "detach_pane", "pane": 3, "end": true}));
    assert!(more.is_err());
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
            complete: true,
            marker: None,
            blanked: 0,
        }),
        json!({
            "type": "pane_content", "text": "a\nb", "columns": 80, "rows": 24, "complete": true
        })
    );
    // A piece of a pane: cut, with the marker to read on from.
    assert_eq!(
        as_json(&Response::PaneContent {
            text: "b".into(),
            columns: 80,
            rows: 24,
            complete: false,
            marker: Some(17),
            blanked: 0,
        }),
        json!({
            "type": "pane_content", "text": "b", "columns": 80, "rows": 24, "complete": false,
            "marker": 17
        })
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
    // That the hardware key waits for a touch says nothing but that.
    assert_eq!(as_json(&Event::KeyWaits {}), json!({"type": "key_waits"}));
    assert_eq!(
        as_json(&Event::CoreFailed {}),
        json!({"type": "core_failed"})
    );
    assert_eq!(
        as_json(&Event::CoreStalled {}),
        json!({"type": "core_stalled"})
    );
    assert_eq!(
        as_json(&Event::CoreRecovered {}),
        json!({"type": "core_recovered"})
    );
    assert_eq!(
        as_json(&Event::VaultWatchFailed {}),
        json!({"type": "vault_watch_failed"})
    );
    assert_eq!(
        as_json(&Event::VaultTimeCountsAgain {}),
        json!({"type": "vault_time_counts_again"})
    );
    // What a pane runs in: the pane and a word, nothing of its program.
    assert_eq!(
        as_json(&Event::PaneRuns {
            runs: mimir_proto::PaneRunsIn::boxed(PaneId(3)),
        }),
        json!({"type": "pane_runs", "runs": {"pane": 3, "runtime": "box"}})
    );
    // That its box names no sender any more: the pane and nothing else.
    assert_eq!(
        as_json(&Event::BoxSendersUnnamed { pane: PaneId(3) }),
        json!({"type": "box_senders_unnamed", "pane": 3})
    );
    // A login in a pane waits for the vault, or waits no longer: the pane
    // and nothing else, no profile, no host, no question of ssh.
    assert_eq!(
        as_json(&Event::LoginWantsVault {
            pane: PaneId(3),
            waits: true,
        }),
        json!({"type": "login_wants_vault", "pane": 3, "waits": true})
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
        as_json(&Request::CopyProductionProfiles {}),
        json!({"type": "copy_production_profiles"})
    );
    assert_eq!(
        as_json(&Response::ProfilesImported {
            added: 2,
            known: 1,
            skipped: 0,
            to_adjust: Vec::new(),
            left_behind: Vec::new(),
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
            for_client: false,
            isolated: false,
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
            for_client: false,
            isolated: false,
        }
    );
    // A pane for an AI client says so; the core opens it only with the
    // profile as it reaches clients.
    assert_eq!(
        as_json(&Request::OpenSshPane {
            profile: "0123456789abcdef0123456789abcdef".to_owned(),
            session: None,
            columns: 80,
            rows: 24,
            for_client: true,
            isolated: false,
        }),
        json!({
            "type": "open_ssh_pane",
            "profile": "0123456789abcdef0123456789abcdef",
            "columns": 80,
            "rows": 24,
            "for_client": true
        })
    );
    // An isolated pane says so where its shell may be made anew, on a host
    // and on this machine; left out, it is none.
    assert_eq!(
        as_json(&Request::OpenSshPane {
            profile: "0123456789abcdef0123456789abcdef".to_owned(),
            session: Some("mimir-01234567-0123456789ab".to_owned()),
            columns: 80,
            rows: 24,
            for_client: false,
            isolated: true,
        })["isolated"],
        json!(true)
    );
    let reopen = |isolated| Request::ReopenPane {
        session: "pane-1".to_owned(),
        directory: None,
        columns: 80,
        rows: 24,
        isolated,
    };
    let plain = json!({
        "type": "reopen_pane",
        "session": "pane-1",
        "columns": 80,
        "rows": 24
    });
    assert_eq!(as_json(&reopen(false)), plain);
    assert_eq!(
        serde_json::from_value::<Request>(plain).unwrap(),
        reopen(false)
    );
    assert_eq!(as_json(&reopen(true))["isolated"], json!(true));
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
        complete: true,
        marker: None,
        blanked: 0,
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
    assert_eq!(
        control(json!({"type": "agents_shown"})),
        ControlRequest::Ui(UiRequest::AgentsShown {})
    );
    assert_eq!(
        control(json!({"type": "sidebar_rows"})),
        ControlRequest::Ui(UiRequest::SidebarRows {})
    );
    let unknown: Result<ControlRequest, _> = serde_json::from_value(json!({"type": "reboot"}));
    assert!(unknown.is_err());
    let extra: Result<ControlRequest, _> =
        serde_json::from_value(json!({"type": "window_info", "force": true}));
    assert!(extra.is_err());
}

#[test]
fn the_test_interface_asks_the_window_what_it_shows_of_the_panes() {
    assert_eq!(
        control(json!({"type": "panes_shown"})),
        ControlRequest::Ui(UiRequest::PanesShown {})
    );
    for (word, page) in [
        ("panes", TestPage::Panes),
        ("overview_terminals", TestPage::OverviewTerminals),
        ("overview_agents", TestPage::OverviewAgents),
        ("hooks", TestPage::Hooks),
        ("ssh", TestPage::Ssh),
        ("vault", TestPage::Vault),
        ("settings", TestPage::Settings),
    ] {
        assert_eq!(
            control(json!({"type": "show_page", "page": word})),
            ControlRequest::Ui(UiRequest::ShowPage { page })
        );
    }
    assert_eq!(
        control(json!({"type": "open_profile_pane", "profile": "p-1"})),
        ControlRequest::Ui(UiRequest::OpenProfilePane {
            profile: "p-1".into()
        })
    );
    assert_eq!(
        control(json!({"type": "answer_hooks_offer", "set_up": true})),
        ControlRequest::Ui(UiRequest::AnswerHooksOffer { set_up: true })
    );
    assert_eq!(
        control(json!({"type": "edit_profile"})),
        ControlRequest::Ui(UiRequest::EditProfile { profile: None })
    );
    assert_eq!(
        control(json!({"type": "edit_profile", "profile": "p-1"})),
        ControlRequest::Ui(UiRequest::EditProfile {
            profile: Some("p-1".into())
        })
    );
    assert_eq!(
        control(json!({"type": "open_key_picker", "pane": 3})),
        ControlRequest::Ui(UiRequest::OpenKeyPicker { pane: PaneId(3) })
    );
    // No page but these, and nothing more in a request.
    for wrong in [
        json!({"type": "show_page", "page": "log"}),
        json!({"type": "open_key_picker"}),
        json!({"type": "show_page"}),
        json!({"type": "panes_shown", "all": true}),
        json!({"type": "answer_hooks_offer"}),
    ] {
        let parsed: Result<ControlRequest, _> = serde_json::from_value(wrong.clone());
        assert!(parsed.is_err(), "{wrong}");
    }

    let shown = ControlResponse::Ui(UiResponse::PanesShown {
        page: "overview".into(),
        overview_view: Some("agents".into()),
        keyboard: None,
        hooks_offer: Some(PaneId(2)),
        host_plan: Some("set_up".into()),
        host_busy: false,
        host_outcome: None,
        panes: vec![PaneShown {
            pane: PaneId(2),
            sidebar: Some(AgentShown {
                state: "working".into(),
                waits_for: Some("subagents".into()),
                subagents: 2,
            }),
            overview: None,
            source: Some("hooks".into()),
            host_tag: "on".into(),
            check: None,
        }],
    });
    assert_eq!(
        as_json(&shown),
        json!({
            "type": "panes_shown", "page": "overview", "overview_view": "agents",
            "keyboard": null, "hooks_offer": 2, "host_plan": "set_up", "host_busy": false,
            "host_outcome": null,
            "panes": [{
                "pane": 2,
                "sidebar": {"state": "working", "waits_for": "subagents", "subagents": 2},
                "overview": null, "source": "hooks", "host_tag": "on",
            }],
        })
    );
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
    // Where the sidebar painted its lines: fixed words, ids and numbers.
    // A line outside the folders and a pane in none leave the folder out.
    let folder = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    assert_eq!(
        as_json(&ControlResponse::Ui(UiResponse::SidebarRows {
            lines: vec![
                SidebarLine {
                    kind: "folder".into(),
                    pane: None,
                    folder: Some(folder.into()),
                    x: 0.,
                    y: 70.,
                    width: 186.,
                    height: 24.,
                },
                SidebarLine {
                    kind: "pane".into(),
                    pane: Some(PaneId(2)),
                    folder: None,
                    x: 0.,
                    y: 94.,
                    width: 186.,
                    height: 24.,
                },
            ],
            panes: vec![
                SidebarPane {
                    pane: PaneId(1),
                    folder: Some(folder.into()),
                },
                SidebarPane {
                    pane: PaneId(2),
                    folder: None,
                },
            ],
        })),
        json!({
            "type": "sidebar_rows",
            "lines": [
                {"kind": "folder", "folder": folder, "x": 0.0, "y": 70.0, "width": 186.0, "height": 24.0},
                {"kind": "pane", "pane": 2, "x": 0.0, "y": 94.0, "width": 186.0, "height": 24.0},
            ],
            "panes": [{"pane": 1, "folder": folder}, {"pane": 2}],
        })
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
fn the_sessions_of_this_machine_without_a_pane_can_be_listed_and_ended() {
    assert_eq!(
        request(json!({"type": "list_sessions_without_pane"})),
        Request::ListSessionsWithoutPane {}
    );
    assert_eq!(
        request(json!({"type": "end_session", "session": "pane-3"})),
        Request::EndSession {
            session: "pane-3".into()
        }
    );
    // Neither names a pane: whoever lets requests in from outside has no
    // pane to refuse them for.
    assert_eq!(Request::ListSessionsWithoutPane {}.pane(), None);
    assert_eq!(
        Request::EndSession {
            session: "pane-3".into()
        }
        .pane(),
        None
    );
}

#[test]
fn only_the_names_mimir_gives_sessions_on_this_machine_have_a_number() {
    use mimir_proto::{pane_session_name, pane_session_number};

    assert_eq!(pane_session_name(7), "pane-7");
    assert_eq!(pane_session_number("pane-7"), Some(7));
    assert_eq!(pane_session_number("pane-12"), Some(12));
    for other in [
        "pane-",
        "pane-07",
        "pane-+7",
        "pane--7",
        "pane-7a",
        "Pane-7",
        "work",
        "mimir-0123abcd-1",
        " pane-7",
    ] {
        assert_eq!(pane_session_number(other), None, "{other:?}");
    }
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
    let save = Request::SaveProfileForm {
        profile: Box::default(),
        opened: Box::default(),
    };
    let json = serde_json::to_value(&save).unwrap();
    assert_eq!(json["type"], "save_profile_form");
    assert_eq!(json["opened"]["port"], 22);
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
        Request::PasteAsText {
            pane,
            text: "x".into(),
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
            lines: None,
            since: None,
        },
        // Whoever lets requests in from outside refuses it for an isolated
        // pane: its directory and its remote are not for a client either.
        Request::PaneRemote { pane },
        // Whether the shell waits says what runs in the pane: refused for
        // an isolated pane like everything else about it.
        Request::ShellWaits { pane },
        // Which agent sits there says it too.
        Request::AgentInFront { pane },
        // And so does where it stands.
        Request::ShellPlace { pane },
    ];
    for request in touching {
        assert_eq!(request.pane(), Some(pane), "{request:?}");
    }
    for request in [
        Request::ListPanes {},
        Request::ListSessions {},
        Request::Host {},
        Request::ListProfiles {},
        // It asks about every pane and names none.
        Request::Agents {},
        Request::PaneBranches {},
        Request::PaneForegrounds {},
    ] {
        assert_eq!(request.pane(), None, "{request:?}");
    }
}

#[test]
fn the_question_about_the_branches_of_all_panes_and_its_answer() {
    use mimir_proto::{GitAt, GitHead, PaneBranch};

    let asked = Request::PaneBranches {};
    assert_eq!(as_json(&asked), json!({"type": "pane_branches"}));
    assert_eq!(request(json!({"type": "pane_branches"})), asked);
    // Nothing can be asked along with it: not one pane, not a directory.
    for more in ["pane", "directory"] {
        let mut with_more = json!({"type": "pane_branches"});
        with_more[more] = json!(1);
        assert!(
            serde_json::from_value::<Request>(with_more).is_err(),
            "{more}"
        );
    }

    let answer = Response::PaneBranches {
        branches: vec![
            PaneBranch {
                pane: PaneId(1),
                head: GitHead {
                    at: GitAt::Branch {
                        name: "feature/x".to_owned(),
                    },
                    worktree: None,
                },
                top: None,
            },
            PaneBranch {
                pane: PaneId(4),
                head: GitHead {
                    at: GitAt::Detached {
                        commit: "1a2b3c4".to_owned(),
                    },
                    worktree: Some("hotfix".to_owned()),
                },
                top: None,
            },
        ],
    };
    let sent = json!({
        "type": "pane_branches",
        "branches": [
            {"pane": 1, "head": {"at": {"kind": "branch", "name": "feature/x"}}},
            {
                "pane": 4,
                "head": {
                    "at": {"kind": "detached", "commit": "1a2b3c4"},
                    "worktree": "hotfix",
                },
            },
        ],
    });
    assert_eq!(as_json(&answer), sent);
    assert_eq!(serde_json::from_value::<Response>(sent).unwrap(), answer);
    // A field that does not belong is refused, here as everywhere.
    let odd = json!({
        "type": "pane_branches",
        "branches": [{"pane": 1, "head": {"at": {"kind": "branch", "name": "x", "commit": "y"}}}],
    });
    assert!(serde_json::from_value::<Response>(odd).is_err());
}

#[test]
fn a_branch_names_the_top_of_its_worktree_only_where_it_is_known() {
    use mimir_proto::{GitAt, GitHead, PaneBranch};

    let head = GitHead {
        at: GitAt::Branch {
            name: "main".to_owned(),
        },
        worktree: Some("hotfix".to_owned()),
    };
    let answer = Response::PaneBranches {
        branches: vec![
            PaneBranch {
                pane: PaneId(2),
                head: head.clone(),
                top: Some("~/src/app-hotfix".to_owned()),
            },
            PaneBranch {
                pane: PaneId(3),
                head,
                top: None,
            },
        ],
    };
    let sent = json!({
        "type": "pane_branches",
        "branches": [
            {
                "pane": 2,
                "head": {"at": {"kind": "branch", "name": "main"}, "worktree": "hotfix"},
                "top": "~/src/app-hotfix",
            },
            {
                "pane": 3,
                "head": {"at": {"kind": "branch", "name": "main"}, "worktree": "hotfix"},
            },
        ],
    });
    assert_eq!(as_json(&answer), sent);
    assert_eq!(serde_json::from_value::<Response>(sent).unwrap(), answer);
    // The top belongs to the pane, not to what Git says is checked out.
    let misplaced = json!({
        "type": "pane_branches",
        "branches": [{"pane": 1, "head": {"at": {"kind": "branch", "name": "x"}, "top": "/srv"}}],
    });
    assert!(serde_json::from_value::<Response>(misplaced).is_err());
}

#[test]
fn the_question_about_the_foregrounds_of_all_panes_and_its_answer() {
    use mimir_proto::PaneForeground;

    let asked = Request::PaneForegrounds {};
    assert_eq!(as_json(&asked), json!({"type": "pane_foregrounds"}));
    assert_eq!(request(json!({"type": "pane_foregrounds"})), asked);
    let mut with_more = json!({"type": "pane_foregrounds"});
    with_more["pane"] = json!(1);
    assert!(serde_json::from_value::<Request>(with_more).is_err());

    let answer = Response::PaneForegrounds {
        foregrounds: vec![
            PaneForeground {
                pane: PaneId(1),
                program: Some("vim".to_owned()),
                directory: Some("mimir-rs".to_owned()),
            },
            PaneForeground {
                pane: PaneId(2),
                program: None,
                directory: None,
            },
        ],
    };
    let sent = json!({
        "type": "pane_foregrounds",
        "foregrounds": [
            {"pane": 1, "program": "vim", "directory": "mimir-rs"},
            {"pane": 2},
        ],
    });
    assert_eq!(as_json(&answer), sent);
    assert_eq!(serde_json::from_value::<Response>(sent).unwrap(), answer);
    let odd = json!({
        "type": "pane_foregrounds",
        "foregrounds": [{"pane": 1, "program": "vim", "title": "x"}],
    });
    assert!(serde_json::from_value::<Response>(odd).is_err());
}

#[test]
fn the_question_about_the_agents_of_all_panes_and_its_answer() {
    use mimir_proto::{AgentKind, AgentState, PaneAgent};

    let asked = Request::Agents {};
    assert_eq!(as_json(&asked), json!({"type": "agents"}));
    assert_eq!(request(json!({"type": "agents"})), asked);
    // Nothing can be asked along with it: not one pane, not what was said.
    for more in ["pane", "known", "turns"] {
        let mut with_more = json!({"type": "agents"});
        with_more[more] = json!(1);
        assert!(
            serde_json::from_value::<Request>(with_more).is_err(),
            "{more}"
        );
    }

    let answer = Response::Agents {
        agents: vec![
            PaneAgent {
                pane: PaneId(2),
                kind: AgentKind::ClaudeCode,
                directory: Some("/home/u/proj".to_owned()),
                state: AgentState::Waiting,
                running: None,
                from_hooks: false,
                subagents: 0,
                waits_for: None,
            },
            // The host did not tell where it works, and no session was read.
            PaneAgent {
                pane: PaneId(5),
                kind: AgentKind::OpenCode,
                directory: None,
                state: AgentState::Unknown,
                running: None,
                from_hooks: false,
                subagents: 0,
                waits_for: None,
            },
        ],
    };
    let sent = json!({
        "type": "agents",
        "agents": [
            {"pane": 2, "kind": "claude_code", "directory": "/home/u/proj", "state": "waiting"},
            {"pane": 5, "kind": "open_code", "state": "unknown"},
        ],
    });
    assert_eq!(as_json(&answer), sent);
    assert_eq!(serde_json::from_value::<Response>(sent).unwrap(), answer);
    // No pane has an agent: an empty list, not a missing one.
    assert_eq!(
        as_json(&Response::Agents { agents: vec![] }),
        json!({"type": "agents", "agents": []})
    );
    for (state, name) in [
        (AgentState::Working, "working"),
        (AgentState::Waiting, "waiting"),
        (AgentState::Done, "done"),
        (AgentState::Unknown, "unknown"),
    ] {
        assert_eq!(as_json(&state), json!(name));
    }
}

#[test]
fn the_agent_of_a_pane_has_no_place_for_what_its_session_says() {
    use mimir_proto::{AgentKind, AgentState, PaneAgent};

    let agent = PaneAgent {
        pane: PaneId(1),
        kind: AgentKind::ClaudeCode,
        directory: Some("/srv/work".to_owned()),
        state: AgentState::Working,
        running: None,
        from_hooks: false,
        subagents: 0,
        waits_for: None,
    };
    // The pane, the kind, where it works, what it does: that is all of it.
    let sent = as_json(&agent);
    let mut fields: Vec<&str> = sent
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort_unstable();
    assert_eq!(fields, ["directory", "kind", "pane", "state"]);
    // Whoever sends more than that is refused: a turn, a text or a session
    // file does not come along unseen.
    for more in ["session", "turns", "text", "stamp", "said"] {
        let mut with_more = sent.clone();
        with_more[more] = json!("what an agent said");
        assert!(
            serde_json::from_value::<PaneAgent>(with_more).is_err(),
            "{more}"
        );
    }
    // The state is one of four words, never a text.
    let mut with_text = sent.clone();
    with_text["state"] = json!("what an agent said");
    assert!(serde_json::from_value::<PaneAgent>(with_text).is_err());
    assert_eq!(serde_json::from_value::<PaneAgent>(sent).unwrap(), agent);
}

#[test]
fn the_tool_an_agent_runs_comes_by_its_name_and_start_and_nothing_else() {
    use mimir_proto::{AgentKind, AgentState, PaneAgent, RunningTool};

    let agent = PaneAgent {
        pane: PaneId(1),
        kind: AgentKind::ClaudeCode,
        directory: None,
        state: AgentState::Working,
        running: Some(RunningTool {
            name: "Bash".to_owned(),
            since_ms: Some(1_791_367_205_000),
        }),
        from_hooks: false,
        subagents: 0,
        waits_for: None,
    };
    let sent = json!({
        "pane": 1,
        "kind": "claude_code",
        "state": "working",
        "running": {"name": "Bash", "since_ms": 1_791_367_205_000_u64},
    });
    assert_eq!(as_json(&agent), sent);
    assert_eq!(serde_json::from_value::<PaneAgent>(sent).unwrap(), agent);

    // Without a time that can be read: the name alone.
    let without_start = PaneAgent {
        running: Some(RunningTool {
            name: "Edit".to_owned(),
            since_ms: None,
        }),
        ..agent.clone()
    };
    let sent = json!({
        "pane": 1,
        "kind": "claude_code",
        "state": "working",
        "running": {"name": "Edit"},
    });
    assert_eq!(as_json(&without_start), sent);
    assert_eq!(
        serde_json::from_value::<PaneAgent>(sent).unwrap(),
        without_start
    );

    // The old form, without the field, still reads: nothing runs.
    let old = json!({"pane": 1, "kind": "claude_code", "state": "working"});
    let read = serde_json::from_value::<PaneAgent>(old.clone()).unwrap();
    assert_eq!(read.running, None);
    assert_eq!(as_json(&read), old);

    // What the call was on does not come along unseen.
    for more in ["on", "input", "command", "text"] {
        let mut with_more = json!({
            "pane": 1,
            "kind": "claude_code",
            "state": "working",
            "running": {"name": "Bash"},
        });
        with_more["running"][more] = json!("rm -rf /");
        assert!(
            serde_json::from_value::<PaneAgent>(with_more).is_err(),
            "{more}"
        );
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
            shell_settings: Vec::new(),
        }),
        json!({
            "type": "vault",
            "status": "locked",
            "kept": [{"profile": "0123456789abcdef0123456789abcdef", "slot": "login"}],
        })
    );
    assert_eq!(
        as_json(&Response::Vault {
            status: VaultStatus::Unlocked,
            kept: Vec::new(),
            shell_settings: vec!["0123456789abcdef0123456789abcdef".to_owned()],
        }),
        json!({
            "type": "vault",
            "status": "unlocked",
            "kept": [],
            "shell_settings": ["0123456789abcdef0123456789abcdef"],
        })
    );
    for (status, name) in [
        (VaultStatus::NotSetUp, "not_set_up"),
        (VaultStatus::Locked, "locked"),
        (VaultStatus::Unlocked, "unlocked"),
        (VaultStatus::Unavailable, "unavailable"),
        (VaultStatus::Missing, "missing"),
    ] {
        assert_eq!(as_json(&status), json!(name));
    }
    assert_eq!(as_json(&ErrorCode::Locked), json!("locked"));
    assert_eq!(as_json(&ErrorCode::WrongSecret), json!("wrong_secret"));
    assert_eq!(
        as_json(&ErrorCode::VaultPlaceRefused),
        json!("vault_place_refused")
    );
    assert_eq!(as_json(&ErrorCode::NoHardLinks), json!("no_hard_links"));
    assert_eq!(
        as_json(&ErrorCode::KeyAlreadyAWay),
        json!("key_already_a_way")
    );
    assert_eq!(as_json(&ErrorCode::KeysNotApart), json!("keys_not_apart"));
    assert_eq!(as_json(&ErrorCode::ProofOver), json!("proof_over"));
    assert_eq!(
        as_json(&ErrorCode::MemoryUnprotected),
        json!("memory_unprotected")
    );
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

/// The fields in which a request to the core carries a secret or a proof
/// for the vault.
const SECRET_FIELDS: [&str; 6] = ["master", "secret", "proof", "pin", "old", "new"];

/// What the wire can say about it, and it is not the proof: no name of a
/// tool is about the vault, and what the window asks the core about the
/// vault does not parse as a tool. A tool called `read_credential` would
/// pass this (finding TQ-3). The proof by behaviour is in two places:
/// `mimir-core/tests/seals.rs::no_control_tool_seals_or_confirms` and its
/// siblings (every tool through the real gate: nothing that gives a right
/// changes, and the window is handed that one call and nothing else), and
/// `mimir-ui/tests/workspace_tool_sweep.rs` (every tool carried out by the
/// real window: no request for the vault, a key or a hook reaches the
/// core). This crate cannot run either: it has neither gate nor window.
///
/// The last part holds on the wire for every tool there is: no realistic
/// call of any tool (`tool_sweep::realistic`, which panics for a tool
/// without one) has a field that carries a secret or a proof.
///
/// Fails if a tool takes a secret: for example with
/// `UnlockVault { master: String }` added to `Tool` in `src/control.rs`.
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
    for call in tool_sweep::realistic(&tool_sweep::Names::usual()) {
        let wire = as_json(&call);
        for field in SECRET_FIELDS {
            assert!(
                wire.get(field).is_none(),
                "{} takes `{field}`: a tool carries no secret",
                call.name()
            );
        }
    }
}

// Managing the vault: its ways in, a hardware key as one of them, another
// master password, and the end of the vault. No password and no PIN here
// is anyone's: the words are made up for the tests.

use mimir_proto::{KeyHeld, KeyRefusal, KeySends, KeyStatus, VaultProof, VaultWay, VaultWayKind};

const TYPED_MASTER: &str = "not-a-real-master-password";
const TYPED_NEW_MASTER: &str = "not-another-real-master-password";
const TYPED_PIN: &str = "not-a-real-pin";
const TYPED_PIN_OF_A_PROOF: &str = "not-the-pin-of-a-real-key";
const KEY_WAY: &str = "0123456789abcdef";
const PASSWORD_WAY: &str = "fedcba9876543210";

fn typed(text: &str) -> SecretText {
    SecretText::new(text.to_owned())
}

fn proof_by_master() -> VaultProof {
    VaultProof::Master {
        master: typed(TYPED_MASTER),
    }
}

fn proof_by_key() -> VaultProof {
    VaultProof::Key {
        way: KEY_WAY.to_owned(),
        pin: typed(TYPED_PIN_OF_A_PROOF),
        confirmed: true,
    }
}

/// Every request that manages the vault, with its form on the wire.
fn requests_that_manage_the_vault() -> Vec<(Request, Value)> {
    vec![
        (Request::VaultWays {}, json!({"type": "vault_ways"})),
        (Request::HardwareKey {}, json!({"type": "hardware_key"})),
        (
            Request::UnlockVaultWithKey {
                way: KEY_WAY.to_owned(),
                pin: typed(TYPED_PIN),
                confirmed: false,
            },
            json!({
                "type": "unlock_vault_with_key",
                "way": KEY_WAY,
                "pin": TYPED_PIN,
                "confirmed": false,
            }),
        ),
        (
            Request::AddVaultKey {
                proof: proof_by_master(),
                name: "Desk key".to_owned(),
                pin: typed(TYPED_PIN),
                confirmed: true,
            },
            json!({
                "type": "add_vault_key",
                "proof": {"by": "master", "master": TYPED_MASTER},
                "name": "Desk key",
                "pin": TYPED_PIN,
                "confirmed": true,
            }),
        ),
        (
            Request::RemoveVaultWay {
                proof: proof_by_key(),
                way: PASSWORD_WAY.to_owned(),
            },
            json!({
                "type": "remove_vault_way",
                "proof": {
                    "by": "key",
                    "way": KEY_WAY,
                    "pin": TYPED_PIN_OF_A_PROOF,
                    "confirmed": true,
                },
                "way": PASSWORD_WAY,
            }),
        ),
        (
            Request::ChangeMasterPassword {
                old: typed(TYPED_MASTER),
                new: typed(TYPED_NEW_MASTER),
            },
            json!({
                "type": "change_master_password",
                "old": TYPED_MASTER,
                "new": TYPED_NEW_MASTER,
            }),
        ),
        (
            Request::DeleteVault {
                proof: proof_by_master(),
                name: "mimir-rs-vault".to_owned(),
            },
            json!({
                "type": "delete_vault",
                "proof": {"by": "master", "master": TYPED_MASTER},
                "name": "mimir-rs-vault",
            }),
        ),
        (
            Request::ConfirmVaultGone {},
            json!({"type": "confirm_vault_gone"}),
        ),
        (
            Request::OpenVaultUnprotected {},
            json!({"type": "open_vault_unprotected"}),
        ),
        (
            Request::StartSealsAnew {
                proof: proof_by_master(),
            },
            json!({
                "type": "start_seals_anew",
                "proof": {"by": "master", "master": TYPED_MASTER},
            }),
        ),
        // Second review of the vault (25 December 2026, VH2-M4): a request
        // of its own for the key of the record.
        (
            Request::MakeRecordKeyAnew {
                proof: proof_by_master(),
            },
            json!({
                "type": "make_record_key_anew",
                "proof": {"by": "master", "master": TYPED_MASTER},
            }),
        ),
        // Any way in may set a further one (decision of the owner of 29
        // December 2026).
        (
            Request::ProveForVaultKey {
                way: KEY_WAY.to_owned(),
                pin: typed(TYPED_PIN),
                confirmed: false,
            },
            json!({
                "type": "prove_for_vault_key",
                "way": KEY_WAY,
                "pin": TYPED_PIN,
                "confirmed": false,
            }),
        ),
        (
            Request::ForgetVaultProof {},
            json!({"type": "forget_vault_proof"}),
        ),
        (
            Request::SetMasterByKey {
                way: KEY_WAY.to_owned(),
                pin: typed(TYPED_PIN),
                confirmed: true,
                new: typed(TYPED_NEW_MASTER),
            },
            json!({
                "type": "set_master_by_key",
                "way": KEY_WAY,
                "pin": TYPED_PIN,
                "confirmed": true,
                "new": TYPED_NEW_MASTER,
            }),
        ),
        (
            Request::KeepOnlyVaultWays {
                proof: VaultProof::Before {},
                drop: vec![KEY_WAY.to_owned()],
                new: Some(typed(TYPED_NEW_MASTER)),
            },
            json!({
                "type": "keep_only_vault_ways",
                "proof": {"by": "before"},
                "drop": [KEY_WAY],
                "new": TYPED_NEW_MASTER,
            }),
        ),
        (
            // Without a new master password there is no word of one.
            Request::KeepOnlyVaultWays {
                proof: VaultProof::Before {},
                drop: vec![KEY_WAY.to_owned()],
                new: None,
            },
            json!({
                "type": "keep_only_vault_ways",
                "proof": {"by": "before"},
                "drop": [KEY_WAY],
            }),
        ),
    ]
}

#[test]
fn a_proof_from_before_says_nothing_but_that() {
    let before = VaultProof::Before {};
    assert_eq!(as_json(&before), json!({"by": "before"}));
    let read = |wire: Value| serde_json::from_value::<VaultProof>(wire);
    assert_eq!(read(json!({"by": "before"})).unwrap(), before);
    assert!(read(json!({"by": "before", "way": KEY_WAY})).is_err());
    let kept = Response::VaultProofKept { seconds: 120 };
    let wire = json!({"type": "vault_proof_kept", "seconds": 120});
    assert_eq!(as_json(&kept), wire);
    assert_eq!(serde_json::from_value::<Response>(wire).unwrap(), kept);
}

#[test]
fn the_requests_that_manage_the_vault_survive_writing_and_reading() {
    let requests = requests_that_manage_the_vault();
    assert_eq!(requests.len(), 16);
    for (request, wire) in requests {
        assert_eq!(as_json(&request), wire, "{request:?}");
        // Read back from the value and from a line of text, as on a socket.
        let read: Request = serde_json::from_value(wire).unwrap();
        assert_eq!(read, request);
        let line = serde_json::to_string(&request).unwrap();
        assert!(!line.contains('\n'));
        assert_eq!(serde_json::from_str::<Request>(&line).unwrap(), request);
        // None of them is about a pane: isolation has nothing to hold back.
        assert_eq!(request.pane(), None, "{request:?}");
    }
}

#[test]
fn a_request_that_manages_the_vault_is_strict_about_what_it_carries() {
    let refused = |wire: Value| {
        assert!(
            serde_json::from_value::<Request>(wire.clone()).is_err(),
            "taken: {wire}"
        );
    };
    // A field that does not belong.
    refused(json!({"type": "vault_ways", "all": true}));
    refused(json!({"type": "hardware_key", "pin": TYPED_PIN}));
    refused(json!({
        "type": "delete_vault",
        "proof": {"by": "master", "master": TYPED_MASTER},
        "name": "mimir-rs-vault",
        "force": true,
    }));
    // The user's extra yes is never on by leaving it out.
    refused(json!({"type": "unlock_vault_with_key", "way": KEY_WAY, "pin": TYPED_PIN}));
    refused(json!({
        "type": "add_vault_key",
        "proof": {"by": "master", "master": TYPED_MASTER},
        "name": "Desk key",
        "pin": TYPED_PIN,
    }));
    refused(json!({
        "type": "remove_vault_way",
        "proof": {"by": "key", "way": KEY_WAY, "pin": TYPED_PIN_OF_A_PROOF},
        "way": PASSWORD_WAY,
    }));
    // No change without a proof, and a proof is one of the two.
    refused(json!({"type": "remove_vault_way", "way": PASSWORD_WAY}));
    refused(json!({"type": "delete_vault", "name": "mimir-rs-vault"}));
    refused(json!({
        "type": "delete_vault",
        "proof": {"by": "nothing"},
        "name": "mimir-rs-vault",
    }));
    refused(json!({
        "type": "delete_vault",
        "proof": {"by": "master", "master": TYPED_MASTER, "way": KEY_WAY},
        "name": "mimir-rs-vault",
    }));
    refused(json!({
        "type": "delete_vault",
        "proof": {"by": "key", "way": KEY_WAY, "confirmed": true},
        "name": "mimir-rs-vault",
    }));
    // A new master password needs the old one.
    refused(json!({"type": "change_master_password", "new": TYPED_NEW_MASTER}));
}

#[test]
fn the_answers_about_the_ways_and_the_hardware_key_survive_writing_and_reading() {
    let mut answers = vec![(
        Response::VaultWays {
            name: "mimir-rs-vault".to_owned(),
            ways: vec![
                VaultWay {
                    id: PASSWORD_WAY.to_owned(),
                    kind: VaultWayKind::MasterPassword,
                    name: String::new(),
                },
                VaultWay {
                    id: KEY_WAY.to_owned(),
                    kind: VaultWayKind::HardwareKey,
                    name: "Desk key".to_owned(),
                },
            ],
        },
        json!({
            "type": "vault_ways",
            "name": "mimir-rs-vault",
            "ways": [
                {"id": PASSWORD_WAY, "kind": "master_password", "name": ""},
                {"id": KEY_WAY, "kind": "hardware_key", "name": "Desk key"},
            ],
        }),
    )];
    // A vault that is not set up has a name and no way in.
    answers.push((
        Response::VaultWays {
            name: "mimir-rs-vault".to_owned(),
            ways: Vec::new(),
        },
        json!({"type": "vault_ways", "name": "mimir-rs-vault", "ways": []}),
    ));
    for (status, wire) in [
        (KeyStatus::Unavailable, json!({"state": "unavailable"})),
        (KeyStatus::NoKey, json!({"state": "no_key"})),
        (KeyStatus::NotSupported, json!({"state": "not_supported"})),
        (
            KeyStatus::Ready {
                tries: 8,
                sends: KeySends::Freely,
            },
            json!({"state": "ready", "tries": 8, "sends": "freely"}),
        ),
        (
            KeyStatus::Ready {
                tries: 4,
                sends: KeySends::AfterYes,
            },
            json!({"state": "ready", "tries": 4, "sends": "after_yes"}),
        ),
        (
            KeyStatus::Ready {
                tries: 3,
                sends: KeySends::NotReserve,
            },
            json!({"state": "ready", "tries": 3, "sends": "not_reserve"}),
        ),
        (
            KeyStatus::Ready {
                tries: 6,
                sends: KeySends::NotThisRun,
            },
            json!({"state": "ready", "tries": 6, "sends": "not_this_run"}),
        ),
    ] {
        answers.push((
            Response::HardwareKey { status },
            json!({"type": "hardware_key", "status": wire}),
        ));
    }
    for (why, name) in [
        (KeyHeld::TriesUnknown, "tries_unknown"),
        (KeyHeld::Reserve, "reserve"),
        (KeyHeld::RunLimit, "run_limit"),
        (KeyHeld::NotAPin, "not_a_pin"),
        (KeyHeld::Unconfirmed, "unconfirmed"),
    ] {
        answers.push((
            Response::KeyHeld {
                why,
                tries: Some(3),
            },
            json!({"type": "key_held", "why": name, "tries": 3}),
        ));
    }
    // Where the count was not read, the answer says so and guesses none.
    answers.push((
        Response::KeyHeld {
            why: KeyHeld::TriesUnknown,
            tries: None,
        },
        json!({"type": "key_held", "why": "tries_unknown", "tries": null}),
    ));
    for (why, name) in [
        (KeyRefusal::NoKey, "no_key"),
        (KeyRefusal::WrongPin, "wrong_pin"),
        (KeyRefusal::NeedsReplug, "needs_replug"),
        (KeyRefusal::Locked, "locked"),
        (KeyRefusal::NotTouched, "not_touched"),
        (KeyRefusal::NotSupported, "not_supported"),
        (KeyRefusal::Other, "other"),
    ] {
        answers.push((
            Response::KeyRefused {
                why,
                tries: Some(7),
            },
            json!({"type": "key_refused", "why": name, "tries": 7}),
        ));
    }
    answers.push((
        Response::KeyRefused {
            why: KeyRefusal::NoKey,
            tries: None,
        },
        json!({"type": "key_refused", "why": "no_key", "tries": null}),
    ));
    answers.push((
        Response::Error {
            code: ErrorCode::TooFewWays,
            message: "too few ways".to_owned(),
        },
        json!({"type": "error", "code": "too_few_ways", "message": "too few ways"}),
    ));

    for (answer, wire) in answers {
        assert_eq!(as_json(&answer), wire, "{answer:?}");
        let read: Response = serde_json::from_value(wire).unwrap();
        assert_eq!(read, answer);
        let line = serde_json::to_string(&answer).unwrap();
        assert_eq!(serde_json::from_str::<Response>(&line).unwrap(), answer);
    }
}

#[test]
fn a_proof_survives_writing_and_reading_in_both_its_forms() {
    for (proof, wire) in [
        (
            proof_by_master(),
            json!({"by": "master", "master": TYPED_MASTER}),
        ),
        (
            proof_by_key(),
            json!({
                "by": "key",
                "way": KEY_WAY,
                "pin": TYPED_PIN_OF_A_PROOF,
                "confirmed": true,
            }),
        ),
    ] {
        assert_eq!(as_json(&proof), wire);
        assert_eq!(serde_json::from_value::<VaultProof>(wire).unwrap(), proof);
    }
}

#[test]
fn printing_a_request_that_manages_the_vault_shows_no_password_no_pin_and_no_proof() {
    let secrets = [
        TYPED_MASTER,
        TYPED_NEW_MASTER,
        TYPED_PIN,
        TYPED_PIN_OF_A_PROOF,
    ];
    let mut printed = Vec::new();
    for (request, _) in requests_that_manage_the_vault() {
        printed.push(format!("{request:?}"));
        printed.push(format!("{request:#?}"));
    }
    for proof in [proof_by_master(), proof_by_key()] {
        printed.push(format!("{proof:?}"));
        printed.push(format!("{proof:#?}"));
    }
    for text in &printed {
        for secret in secrets {
            assert!(!text.contains(secret), "{secret:?} shows in {text}");
        }
    }
    // What is printed still says which request it is and what it names:
    // the way and the name of the vault are no secrets.
    let says = |word: &str| printed.iter().any(|text| text.contains(word));
    assert!(says("UnlockVaultWithKey"));
    assert!(says(KEY_WAY));
    assert!(says("mimir-rs-vault"));
    assert!(says("SecretText(..)"));
}

/// By the names and the wire, like the test above, and with the same
/// limit: a tool called `rekey` would pass. What a tool does is swept by
/// behaviour in `mimir-core/tests/seals.rs::no_control_tool_seals_or_confirms`
/// (through the real gate) and in `mimir-ui/tests/workspace_tool_sweep.rs`
/// (carried out by the real window: none of the requests listed here, and
/// no other that manages the vault or a key, reaches the core).
///
/// What holds here for every tool there is: the wire form of no realistic
/// call (`tool_sweep::realistic`) is taken as one of these requests.
///
/// Fails if a tool and a request that manages the vault share their wire
/// form: for example with `DeleteVault { proof: VaultProof, name: String }`
/// added to `Tool` in `src/control.rs` (it needs a call in
/// `tool_sweep.rs`, and that call then parses as `Request::DeleteVault`).
#[test]
fn an_ai_client_has_no_tool_that_manages_the_vault_or_reaches_a_hardware_key() {
    use mimir_proto::control::{ClientMessage, Tool};
    // No tool is about the vault, a master password or a hardware key ...
    for name in Tool::NAMES {
        for word in ["vault", "password", "hardware_key"] {
            assert!(!name.contains(word), "{name}");
        }
    }
    // ... and each request that manages the vault, by its name: it is no
    // tool, and a call cannot carry it. No tool lists the ways, asks the
    // key, sends a PIN, changes the master password or deletes the vault.
    let requests = requests_that_manage_the_vault();
    let names: Vec<&str> = requests
        .iter()
        .map(|(_, wire)| wire["type"].as_str().expect("a name"))
        .collect();
    assert_eq!(
        names,
        [
            "vault_ways",
            "hardware_key",
            "unlock_vault_with_key",
            "add_vault_key",
            "remove_vault_way",
            "change_master_password",
            "delete_vault",
            "confirm_vault_gone",
            "open_vault_unprotected",
            "start_seals_anew",
            "make_record_key_anew",
            "prove_for_vault_key",
            "forget_vault_proof",
            "set_master_by_key",
            // With a new master password, and without one.
            "keep_only_vault_ways",
            "keep_only_vault_ways",
        ]
    );
    for (name, (_, wire)) in names.iter().zip(&requests) {
        assert!(!Tool::NAMES.contains(name), "{name} is a tool");
        assert!(
            serde_json::from_value::<Tool>(wire.clone()).is_err(),
            "{name} is taken as a tool"
        );
        let call = json!({"type": "call", "id": 1, "tool": wire});
        assert!(
            serde_json::from_value::<ClientMessage>(call).is_err(),
            "{name} is taken in a call"
        );
    }
    for call in tool_sweep::realistic(&tool_sweep::Names::usual()) {
        let wire = as_json(&call);
        if let Ok(taken) = serde_json::from_value::<Request>(wire) {
            assert!(
                requests.iter().all(|(request, _)| {
                    std::mem::discriminant(request) != std::mem::discriminant(&taken)
                }),
                "the call of {} is taken as a request that manages the vault",
                call.name()
            );
        }
    }
}

#[test]
fn the_question_about_the_remote_of_a_pane_and_its_answer() {
    let asked = Request::PaneRemote { pane: PaneId(3) };
    assert_eq!(as_json(&asked), json!({"type": "pane_remote", "pane": 3}));
    assert_eq!(request(json!({"type": "pane_remote", "pane": 3})), asked);
    for more in ["known", "directory", "remote"] {
        let mut with_more = json!({"type": "pane_remote", "pane": 3});
        with_more[more] = json!("x");
        assert!(
            serde_json::from_value::<Request>(with_more).is_err(),
            "{more}"
        );
    }

    let found = Response::PaneRemote {
        remote: Some("https://example.org/a/b".to_owned()),
    };
    assert_eq!(
        as_json(&found),
        json!({"type": "pane_remote", "remote": "https://example.org/a/b"})
    );
    let none = Response::PaneRemote { remote: None };
    assert_eq!(
        as_json(&none),
        json!({"type": "pane_remote", "remote": null})
    );
}

#[test]
fn the_question_whether_the_shell_of_a_pane_waits_and_its_answer() {
    let asked = Request::ShellWaits { pane: PaneId(3) };
    assert_eq!(as_json(&asked), json!({"type": "shell_waits", "pane": 3}));
    assert_eq!(request(json!({"type": "shell_waits", "pane": 3})), asked);
    let mut with_more = json!({"type": "shell_waits", "pane": 3});
    with_more["command"] = json!("ls");
    assert!(serde_json::from_value::<Request>(with_more).is_err());

    for (waits, written) in [
        (Some(true), json!(true)),
        (Some(false), json!(false)),
        (None, json!(null)),
    ] {
        assert_eq!(
            as_json(&Response::ShellWaits { waits }),
            json!({"type": "shell_waits", "waits": written})
        );
    }
}

/// The production change this fails for: "cannot tell" and "another program"
/// becoming one word, or an agent being named without the start of its
/// process.
#[test]
fn the_question_which_agent_sits_at_the_terminal_and_its_three_answers() {
    use mimir_proto::{AgentEvidence, AgentInFront, AgentProgram, InFront};

    let asked = Request::AgentInFront { pane: PaneId(3) };
    assert_eq!(
        as_json(&asked),
        json!({"type": "agent_in_front", "pane": 3})
    );
    assert_eq!(request(json!({"type": "agent_in_front", "pane": 3})), asked);

    let agent = InFront::Agent(AgentInFront {
        program: AgentProgram::Codex,
        process: 41,
        started: 9,
        evidence: AgentEvidence::Proof,
        path: Some("/usr/bin/codex".to_owned()),
    });
    // What a host says is another word, and names no path.
    let on_a_host = InFront::Agent(AgentInFront {
        program: AgentProgram::ClaudeCode,
        process: 41,
        started: 0,
        evidence: AgentEvidence::HostSays,
        path: None,
    });
    for (front, written) in [
        (
            agent,
            json!({"agent": {"program": "codex", "process": 41, "started": 9,
                "evidence": "proof", "path": "/usr/bin/codex"}}),
        ),
        (
            on_a_host,
            json!({"agent": {"program": "claude_code", "process": 41, "started": 0,
                "evidence": "host_says"}}),
        ),
        (InFront::Other, json!("other")),
        (InFront::Unknown, json!("unknown")),
    ] {
        assert_eq!(
            as_json(&Response::AgentInFront { front }),
            json!({"type": "agent_in_front", "front": written})
        );
    }
    assert_eq!(InFront::default(), InFront::Unknown);
    let half = json!({"agent": {"program": "codex", "process": 41}});
    assert!(serde_json::from_value::<InFront>(half).is_err());
}

/// Text and Enter for an agent. The production change this fails for: the
/// request not naming its pane (whoever lets requests in from outside
/// refuses those for an isolated pane by it), or the rule for its text
/// letting an Enter or a control character through.
#[test]
fn text_and_enter_for_an_agent_and_what_counts_as_its_text() {
    use mimir_proto::{is_text_for_an_agent, MOST_TEXT_FOR_AN_AGENT};

    let asked = Request::TalkTo {
        pane: PaneId(3),
        text: Some("hello".to_owned()),
        enter: true,
    };
    assert_eq!(
        as_json(&asked),
        json!({"type": "talk_to", "pane": 3, "text": "hello", "enter": true})
    );
    assert_eq!(asked.pane(), Some(PaneId(3)));
    let enter_alone = Request::TalkTo {
        pane: PaneId(3),
        text: None,
        enter: true,
    };
    assert_eq!(
        request(json!({"type": "talk_to", "pane": 3, "enter": true})),
        enter_alone
    );

    for text in ["hello", "two\nlines", "ünïcödé", "a / in the middle"] {
        assert!(is_text_for_an_agent(text), "{text:?}");
    }
    let long = "x".repeat(MOST_TEXT_FOR_AN_AGENT + 1);
    for text in [
        "",
        "enter\r",
        "exit\rsudo true",
        "\u{1b}[201~",
        "tab\there",
        "line\u{2028}break",
        "\u{feff}/exit",
        long.as_str(),
    ] {
        assert!(!is_text_for_an_agent(text), "{text:?}");
    }
    assert!(is_text_for_an_agent(&"x".repeat(MOST_TEXT_FOR_AN_AGENT)));
}

/// What the gate asks for a pane in auto mode. The production change this
/// fails for: the question about a process being let in from outside, where
/// it would tell an isolated pane.
#[test]
fn the_questions_where_a_shell_stands_and_where_a_process_runs_and_their_answers() {
    use mimir_proto::reach::Reach;

    let place = Request::ShellPlace { pane: PaneId(3) };
    let written = json!({"type": "shell_place", "pane": 3});
    assert_eq!(as_json(&place), written);
    assert_eq!(request(written), place);
    assert_eq!(place.reach(), Reach::Pane(PaneId(3)));
    assert_eq!(
        as_json(&Response::ShellPlace {
            directory: Some("/home/dev/project".into()),
            homes: vec!["/home/dev".into()],
        }),
        json!({
            "type": "shell_place",
            "directory": "/home/dev/project",
            "homes": ["/home/dev"],
        })
    );

    let process = Request::PaneOfProcess { pid: 4711 };
    let written = json!({"type": "pane_of_process", "pid": 4711});
    assert_eq!(as_json(&process), written);
    assert_eq!(request(written), process);
    assert_eq!(process.reach(), Reach::WindowOnly);
    assert_eq!(process.pane(), None);
    assert_eq!(
        as_json(&Response::PaneOfProcess {
            pane: Some(PaneId(3))
        }),
        json!({"type": "pane_of_process", "pane": 3})
    );
}

#[test]
fn an_agent_whose_state_its_hooks_told_says_so_and_only_then() {
    use mimir_proto::{AgentKind, AgentState, PaneAgent};

    let hooked = PaneAgent {
        pane: PaneId(2),
        kind: AgentKind::ClaudeCode,
        directory: None,
        state: AgentState::Waiting,
        running: None,
        from_hooks: true,
        subagents: 0,
        waits_for: None,
    };
    let sent = json!({
        "pane": 2,
        "kind": "claude_code",
        "state": "waiting",
        "from_hooks": true,
    });
    assert_eq!(as_json(&hooked), sent);
    assert_eq!(serde_json::from_value::<PaneAgent>(sent).unwrap(), hooked);

    // From the session file: the field is left out, and a message without
    // it reads as one from the file.
    let from_file = PaneAgent {
        from_hooks: false,
        ..hooked.clone()
    };
    let sent = json!({"pane": 2, "kind": "claude_code", "state": "waiting"});
    assert_eq!(as_json(&from_file), sent);
    assert_eq!(
        serde_json::from_value::<PaneAgent>(sent).unwrap(),
        from_file
    );
    // It is a yes or a no, nothing else.
    let odd = json!({"pane": 2, "kind": "claude_code", "state": "waiting", "from_hooks": "yes"});
    assert!(serde_json::from_value::<PaneAgent>(odd).is_err());
}

#[test]
fn an_agent_says_how_many_subagents_it_runs_and_what_it_waits_for() {
    use mimir_proto::{AgentKind, AgentState, PaneAgent, WaitsFor};

    let manager = PaneAgent {
        pane: PaneId(3),
        kind: AgentKind::ClaudeCode,
        directory: None,
        state: AgentState::Working,
        running: None,
        from_hooks: true,
        subagents: 3,
        waits_for: Some(WaitsFor::Subagents),
    };
    let sent = json!({
        "pane": 3,
        "kind": "claude_code",
        "state": "working",
        "from_hooks": true,
        "subagents": 3,
        "waits_for": "subagents",
    });
    assert_eq!(as_json(&manager), sent);
    assert_eq!(serde_json::from_value::<PaneAgent>(sent).unwrap(), manager);

    for (what, name) in [
        (WaitsFor::Permission, "permission"),
        (WaitsFor::Input, "input"),
        (WaitsFor::Subagents, "subagents"),
    ] {
        assert_eq!(as_json(&what), json!(name));
        assert_eq!(
            serde_json::from_value::<WaitsFor>(json!(name)).unwrap(),
            what
        );
    }

    // No subagents and nothing to wait for: both are left out, and a
    // message without them reads as before.
    let plain = PaneAgent {
        subagents: 0,
        waits_for: None,
        ..manager.clone()
    };
    let sent = json!({"pane": 3, "kind": "claude_code", "state": "working", "from_hooks": true});
    assert_eq!(as_json(&plain), sent);
    assert_eq!(serde_json::from_value::<PaneAgent>(sent).unwrap(), plain);

    // A count is a number, what it waits for one of three words.
    for (key, odd) in [
        ("subagents", json!("3")),
        ("subagents", json!(-1)),
        ("waits_for", json!("the user")),
        ("waits_for", json!(1)),
    ] {
        let mut with_odd = json!({"pane": 3, "kind": "claude_code", "state": "working"});
        with_odd[key] = odd;
        assert!(
            serde_json::from_value::<PaneAgent>(with_odd).is_err(),
            "{key}"
        );
    }
}

#[test]
fn when_a_session_was_made_is_asked_by_its_pane_and_told_only_where_known() {
    let asked = request(json!({"type": "session_made", "pane": 3}));
    assert_eq!(asked, Request::SessionMade { pane: PaneId(3) });
    // Whoever lets requests in from outside the window refuses it for an
    // isolated pane.
    assert_eq!(asked.pane(), Some(PaneId(3)));
    assert_eq!(
        as_json(&Response::SessionMade {
            session: Some("pane-3".into()),
            created: Some(1_766_000_000),
        }),
        json!({"type": "session_made", "session": "pane-3", "created": 1_766_000_000u64})
    );
    assert_eq!(
        as_json(&Response::SessionMade {
            session: None,
            created: None,
        }),
        json!({"type": "session_made"})
    );
}

#[test]
fn the_sessions_on_a_host_are_described_for_the_window_alone() {
    use mimir_proto::SessionOnHost;
    const PROFILE: &str = "0123456789abcdef0123456789abcdef";
    const SESSION: &str = "mimir-01234567-0123456789ab";

    assert_eq!(
        request(json!({"type": "describe_sessions_on_host", "profile": PROFILE})),
        Request::DescribeSessionsOnHost {
            profile: PROFILE.into()
        }
    );
    assert_eq!(
        request(json!({"type": "host_connected", "profile": PROFILE})),
        Request::HostConnected {
            profile: PROFILE.into()
        }
    );
    // Neither names a pane.
    assert_eq!(
        Request::DescribeSessionsOnHost {
            profile: PROFILE.into()
        }
        .pane(),
        None
    );
    assert_eq!(
        Request::HostConnected {
            profile: PROFILE.into()
        }
        .pane(),
        None
    );

    let described = Response::SessionsOnHostDescribed {
        connected: true,
        sessions: vec![
            SessionOnHost {
                session: SESSION.into(),
                program: Some("claude".into()),
                age_seconds: Some(10_800),
                directory: None,
                attached: false,
            },
            // What the host could not say is left out.
            SessionOnHost {
                session: "mimir-01234567-feedfeedfeed".into(),
                program: None,
                age_seconds: None,
                directory: None,
                attached: false,
            },
        ],
    };
    let sent = json!({
        "type": "sessions_on_host_described",
        "connected": true,
        "sessions": [
            {"session": SESSION, "program": "claude", "age_seconds": 10800},
            {"session": "mimir-01234567-feedfeedfeed"}
        ]
    });
    assert_eq!(as_json(&described), sent);
    assert_eq!(serde_json::from_value::<Response>(sent).unwrap(), described);
    assert_eq!(
        as_json(&Response::HostConnection { connected: false }),
        json!({"type": "host_connection", "connected": false})
    );

    // A session that says more than this is no such session, and an age is
    // a number that is not negative.
    for odd in [
        json!({"session": SESSION, "command": "claude --resume"}),
        json!({"session": SESSION, "age_seconds": -1}),
        json!({"session": SESSION, "age_seconds": "3 h"}),
        json!({"program": "claude"}),
    ] {
        assert!(
            serde_json::from_value::<SessionOnHost>(odd.clone()).is_err(),
            "{odd}"
        );
    }
}
#[test]
fn a_session_on_a_host_tells_its_directory_and_whether_it_is_connected_elsewhere() {
    use mimir_proto::SessionOnHost;
    const SESSION: &str = "mimir-01234567-0123456789ab";

    let described = SessionOnHost {
        session: SESSION.into(),
        program: Some("claude".into()),
        age_seconds: Some(60),
        directory: Some("~/src/mimir".into()),
        attached: true,
    };
    let sent = json!({
        "session": SESSION,
        "program": "claude",
        "age_seconds": 60,
        "directory": "~/src/mimir",
        "attached": true
    });
    assert_eq!(as_json(&described), sent);
    assert_eq!(
        serde_json::from_value::<SessionOnHost>(sent).unwrap(),
        described
    );
    // Nobody attached and no directory: neither is written, and an answer
    // without them means just that.
    let quiet = json!({"session": SESSION});
    let read = serde_json::from_value::<SessionOnHost>(quiet.clone()).unwrap();
    assert_eq!(read.directory, None);
    assert!(!read.attached);
    assert_eq!(as_json(&read), quiet);
    // Attached is yes or no, nothing else.
    for odd in [
        json!({"session": SESSION, "attached": 1}),
        json!({"session": SESSION, "attached": "yes"}),
        json!({"session": SESSION, "directory": 7}),
    ] {
        assert!(
            serde_json::from_value::<SessionOnHost>(odd.clone()).is_err(),
            "{odd}"
        );
    }
}

#[test]
fn the_question_about_the_load_of_the_hosts_of_all_panes_and_its_answer() {
    use mimir_proto::{CpuLoad, HostLoad, PaneLoad};

    let asked = Request::PaneLoads {};
    assert_eq!(as_json(&asked), json!({"type": "pane_loads"}));
    assert_eq!(request(json!({"type": "pane_loads"})), asked);
    // It asks about every pane and names none; nothing can be asked along
    // with it, not one pane and not one host.
    assert_eq!(asked.pane(), None);
    for more in ["pane", "host", "profile"] {
        let mut with_more = json!({"type": "pane_loads"});
        with_more[more] = json!(1);
        assert!(
            serde_json::from_value::<Request>(with_more).is_err(),
            "{more}"
        );
    }

    let answer = Response::PaneLoads {
        loads: vec![
            PaneLoad {
                pane: PaneId(1),
                load: HostLoad {
                    cpu: Some(CpuLoad {
                        hundredths: 243,
                        cpus: 4,
                    }),
                    memory_percent: Some(52),
                },
            },
            PaneLoad {
                pane: PaneId(3),
                load: HostLoad {
                    cpu: None,
                    memory_percent: Some(91),
                },
            },
            PaneLoad {
                pane: PaneId(4),
                load: HostLoad {
                    cpu: Some(CpuLoad {
                        hundredths: 0,
                        cpus: 1,
                    }),
                    memory_percent: None,
                },
            },
        ],
    };
    let sent = json!({
        "type": "pane_loads",
        "loads": [
            {"pane": 1, "load": {"cpu": {"hundredths": 243, "cpus": 4}, "memory_percent": 52}},
            {"pane": 3, "load": {"memory_percent": 91}},
            {"pane": 4, "load": {"cpu": {"hundredths": 0, "cpus": 1}}},
        ],
    });
    assert_eq!(as_json(&answer), sent);
    assert_eq!(serde_json::from_value::<Response>(sent).unwrap(), answer);
    // A field that does not belong is refused, here as everywhere: not the
    // name of a host, not a number of its own.
    for odd in [
        json!({"type": "pane_loads", "loads": [{"pane": 1, "load": {}, "host": "x"}]}),
        json!({"type": "pane_loads", "loads": [{"pane": 1, "load": {"swap_percent": 1}}]}),
        json!({"type": "pane_loads", "loads": [{"pane": 1, "load": {"cpu": {"hundredths": 1, "cpus": 1, "five": 2}}}]}),
        // A share is a whole percent that fits in a byte.
        json!({"type": "pane_loads", "loads": [{"pane": 1, "load": {"memory_percent": 256}}]}),
        json!({"type": "pane_loads", "loads": [{"pane": 1, "load": {"memory_percent": -1}}]}),
        json!({"type": "pane_loads", "loads": [{"pane": 1, "load": {"cpu": {"hundredths": 1.5, "cpus": 1}}}]}),
    ] {
        assert!(
            serde_json::from_value::<Response>(odd.clone()).is_err(),
            "{odd}"
        );
    }
}

// Fails if an answer without the field is refused, or read as "the keys are
// different devices": that is what the page recommends to remove the master
// password on.
#[test]
fn an_answer_that_does_not_name_the_keys_apart_reads_as_not_known() {
    let health = |more: Value| {
        let mut health = json!({
            "layout": "current", "missing": [], "rolled_back": [], "foreign": [],
            "deleted_while_locked": [], "keys_to_ask": [], "keys_answered": [],
            "keys_without_pin": [], "keys_pin_changed": [], "keys_pin_claimed": [],
            "record_orphaned": false, "ways_changed": false, "ways_interrupted": false,
            "ways_unvouched": false, "ways_differing": [], "record_set_aside": 0,
            "new_key_gives_up": [],
        });
        if !more.is_null() {
            health["keys_apart"] = more;
        }
        health
    };
    let read = |sent: Value| serde_json::from_value::<mimir_proto::VaultHealth>(sent).unwrap();
    let without = read(health(Value::Null));
    assert!(without.keys_apart.is_empty());
    assert_eq!(as_json(&without), health(Value::Null), "nothing is added");
    let with = read(health(json!(["w-1", "w-2"])));
    assert_eq!(with.keys_apart, ["w-1", "w-2"]);
    assert_eq!(as_json(&with), health(json!(["w-1", "w-2"])));
}
