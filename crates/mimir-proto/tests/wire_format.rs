//! The JSON form of the messages. Clients outside this repository rely on
//! it, so a change here is a change of the interface.

use mimir_proto::{Event, Exit, PaneId, ReadScope, Request, Response};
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
