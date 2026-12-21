//! The event that a host wrote to the clipboard: its JSON form, and that
//! printing it shows nothing of the text.

use mimir_proto::{ClipboardText, Event, PaneId};
use serde_json::json;

fn written(text: &str) -> Event {
    Event::ClipboardWrite {
        pane: PaneId(3),
        primary: false,
        text: ClipboardText::new(text.to_owned()),
    }
}

#[test]
fn the_event_carries_the_pane_the_place_and_the_text() {
    let event = written("hunter2");

    assert_eq!(
        serde_json::to_value(&event).unwrap(),
        json!({"type": "clipboard_write", "pane": 3, "primary": false, "text": "hunter2"})
    );
    let back: Event = serde_json::from_value(json!({
        "type": "clipboard_write", "pane": 3, "primary": true, "text": "x"
    }))
    .unwrap();
    assert_eq!(
        back,
        Event::ClipboardWrite {
            pane: PaneId(3),
            primary: true,
            text: ClipboardText::new("x".to_owned()),
        }
    );
}

#[test]
fn printing_the_event_shows_the_length_and_not_the_text() {
    let printed = format!("{:?}", written("hunter2"));

    assert!(!printed.contains("hunter2"), "{printed}");
    assert!(printed.contains("7 bytes"), "{printed}");
    assert!(printed.contains("ClipboardWrite"), "{printed}");
}
