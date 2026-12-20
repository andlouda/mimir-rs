//! Mouse reports for programs that asked for the mouse, in the encodings of
//! xterm ("XTerm Control Sequences", section "Mouse Tracking").

use mimir_term::MouseAction::{Motion, Press, Release};
use mimir_term::MouseButton::{Left, Middle, Right, WheelDown, WheelUp};
use mimir_term::MouseReporting::{Clicks, Drag, Off};
use mimir_term::{
    encode_mouse, KeyModifiers, MouseAction, MouseButton, MouseModes, MouseReporting, Terminal,
};

const NONE: KeyModifiers = KeyModifiers {
    shift: false,
    control: false,
    alt: false,
};
const SHIFT: KeyModifiers = KeyModifiers {
    shift: true,
    ..NONE
};
const ALT: KeyModifiers = KeyModifiers { alt: true, ..NONE };
const CONTROL: KeyModifiers = KeyModifiers {
    control: true,
    ..NONE
};
const ALL: KeyModifiers = KeyModifiers {
    shift: true,
    control: true,
    alt: true,
};

/// Mode 1003: every movement is reported.
const ANY_MOTION: MouseReporting = MouseReporting::Motion;

/// The original encoding of xterm.
fn original(reporting: MouseReporting) -> MouseModes {
    MouseModes {
        reporting,
        sgr: false,
        utf8: false,
    }
}

/// Mode 1006.
fn sgr(reporting: MouseReporting) -> MouseModes {
    MouseModes {
        sgr: true,
        ..original(reporting)
    }
}

/// Mode 1005.
fn utf8(reporting: MouseReporting) -> MouseModes {
    MouseModes {
        utf8: true,
        ..original(reporting)
    }
}

/// The report for an event without modifier keys.
fn event(
    action: MouseAction,
    button: Option<MouseButton>,
    column: usize,
    row: usize,
    modes: MouseModes,
) -> Option<Vec<u8>> {
    encode_mouse(action, button, NONE, column, row, modes)
}

/// A report as text; the SGR encoding is plain ASCII.
fn text(report: Option<Vec<u8>>) -> Option<String> {
    report.map(|bytes| String::from_utf8(bytes).unwrap())
}

/// A report in the original encoding from the bytes after `CSI M`.
fn csi_m(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut report = b"\x1b[M".to_vec();
    report.extend_from_slice(bytes);
    Some(report)
}

/// A report in the original encoding: the code, then column and row counted
/// from 1, each plus 32.
fn plus_32(code: u8, column: u8, row: u8) -> Option<Vec<u8>> {
    csi_m(&[32 + code, 32 + column, 32 + row])
}

#[test]
fn a_program_that_did_not_ask_gets_nothing() {
    for modes in [original(Off), sgr(Off), utf8(Off)] {
        assert_eq!(event(Press, Some(Left), 0, 0, modes), None);
        assert_eq!(event(Release, Some(Left), 0, 0, modes), None);
        assert_eq!(event(Motion, Some(Left), 0, 0, modes), None);
        assert_eq!(event(Motion, None, 0, 0, modes), None);
        assert_eq!(event(Press, Some(WheelUp), 0, 0, modes), None);
    }
}

#[test]
fn sgr_ends_a_press_with_an_upper_case_m_and_a_release_with_a_lower_case_one() {
    let modes = sgr(Clicks);
    let pressed = event(Press, Some(Left), 0, 0, modes);
    assert_eq!(pressed, Some(b"\x1b[<0;1;1M".to_vec()));
    let released = event(Release, Some(Left), 0, 0, modes);
    assert_eq!(released, Some(b"\x1b[<0;1;1m".to_vec()));
}

#[test]
fn sgr_counts_column_and_row_from_one_without_an_upper_limit() {
    let report = text(event(Press, Some(Left), 9, 4, sgr(Clicks)));
    assert_eq!(report.as_deref(), Some("\x1b[<0;10;5M"));
    let report = text(event(Press, Some(Left), 999, 499, sgr(Clicks)));
    assert_eq!(report.as_deref(), Some("\x1b[<0;1000;500M"));
}

#[test]
fn sgr_names_the_button_on_press_and_on_release() {
    let modes = sgr(Clicks);
    for (button, code) in [(Left, 0), (Middle, 1), (Right, 2)] {
        let pressed = text(event(Press, Some(button), 2, 1, modes));
        assert_eq!(pressed, Some(format!("\x1b[<{code};3;2M")));
        let released = text(event(Release, Some(button), 2, 1, modes));
        assert_eq!(released, Some(format!("\x1b[<{code};3;2m")));
    }
}

#[test]
fn the_wheel_is_pressed_and_never_released() {
    let modes = sgr(Clicks);
    let up = text(event(Press, Some(WheelUp), 0, 0, modes));
    assert_eq!(up.as_deref(), Some("\x1b[<64;1;1M"));
    let down = text(event(Press, Some(WheelDown), 0, 0, modes));
    assert_eq!(down.as_deref(), Some("\x1b[<65;1;1M"));
    assert_eq!(event(Release, Some(WheelUp), 0, 0, modes), None);
    assert_eq!(event(Release, Some(WheelDown), 0, 0, modes), None);

    let modes = original(Clicks);
    let up = event(Press, Some(WheelUp), 0, 0, modes);
    assert_eq!(up, plus_32(64, 1, 1));
    let down = event(Press, Some(WheelDown), 0, 0, modes);
    assert_eq!(down, Some(b"\x1b[Ma!!".to_vec()));
    assert_eq!(event(Release, Some(WheelUp), 0, 0, modes), None);
}

#[test]
fn modifier_keys_add_to_the_code() {
    let modes = sgr(Clicks);
    for (modifiers, code) in [(SHIFT, 4), (ALT, 8), (CONTROL, 16), (ALL, 28)] {
        let report = text(encode_mouse(Press, Some(Left), modifiers, 0, 0, modes));
        assert_eq!(report, Some(format!("\x1b[<{code};1;1M")));
    }
    let report = text(encode_mouse(Press, Some(Right), CONTROL, 0, 0, modes));
    assert_eq!(report.as_deref(), Some("\x1b[<18;1;1M"));
    let report = text(encode_mouse(Press, Some(WheelUp), SHIFT, 0, 0, modes));
    assert_eq!(report.as_deref(), Some("\x1b[<68;1;1M"));
    let report = text(encode_mouse(Release, Some(Left), ALT, 0, 0, modes));
    assert_eq!(report.as_deref(), Some("\x1b[<8;1;1m"));
}

#[test]
fn clicks_alone_report_no_movement() {
    for modes in [sgr(Clicks), original(Clicks), utf8(Clicks)] {
        assert_eq!(event(Motion, Some(Left), 3, 3, modes), None);
        assert_eq!(event(Motion, None, 3, 3, modes), None);
    }
}

#[test]
fn drag_reports_movement_while_a_button_is_held() {
    let modes = sgr(Drag);
    for (button, code) in [(Left, 32), (Middle, 33), (Right, 34)] {
        let report = text(event(Motion, Some(button), 5, 2, modes));
        assert_eq!(report, Some(format!("\x1b[<{code};6;3M")));
    }
    assert_eq!(event(Motion, None, 5, 2, modes), None);

    // Presses and releases come as with clicks alone.
    let pressed = text(event(Press, Some(Left), 5, 2, modes));
    assert_eq!(pressed.as_deref(), Some("\x1b[<0;6;3M"));
    let released = text(event(Release, Some(Left), 5, 2, modes));
    assert_eq!(released.as_deref(), Some("\x1b[<0;6;3m"));
}

#[test]
fn motion_reports_every_movement() {
    let modes = sgr(ANY_MOTION);
    let held = text(event(Motion, Some(Left), 5, 2, modes));
    assert_eq!(held.as_deref(), Some("\x1b[<32;6;3M"));
    // Without a button the code is that of no button, 3, plus 32.
    let free = text(event(Motion, None, 5, 2, modes));
    assert_eq!(free.as_deref(), Some("\x1b[<35;6;3M"));
}

#[test]
fn modifier_keys_add_to_the_code_of_a_movement() {
    let modes = sgr(Drag);
    let report = text(encode_mouse(Motion, Some(Left), CONTROL, 0, 0, modes));
    assert_eq!(report.as_deref(), Some("\x1b[<48;1;1M"));
    let modes = sgr(ANY_MOTION);
    let report = text(encode_mouse(Motion, None, SHIFT, 0, 0, modes));
    assert_eq!(report.as_deref(), Some("\x1b[<39;1;1M"));
}

#[test]
fn events_that_cannot_happen_are_not_reported() {
    let modes = sgr(ANY_MOTION);
    assert_eq!(event(Press, None, 0, 0, modes), None);
    assert_eq!(event(Release, None, 0, 0, modes), None);
    assert_eq!(event(Motion, Some(WheelUp), 0, 0, modes), None);
    assert_eq!(event(Motion, Some(WheelDown), 0, 0, modes), None);
}

#[test]
fn the_original_encoding_is_three_bytes_each_plus_32() {
    let modes = original(Clicks);
    // The left button in the top left cell: 32 + 0, 32 + 1, 32 + 1.
    let pressed = event(Press, Some(Left), 0, 0, modes);
    assert_eq!(pressed, Some(b"\x1b[M !!".to_vec()));
    let pressed = event(Press, Some(Middle), 0, 0, modes);
    assert_eq!(pressed, plus_32(1, 1, 1));
    let pressed = event(Press, Some(Right), 0, 0, modes);
    assert_eq!(pressed, plus_32(2, 1, 1));
    let pressed = event(Press, Some(Left), 10, 5, modes);
    assert_eq!(pressed, plus_32(0, 11, 6));
}

#[test]
fn a_release_in_the_original_encoding_does_not_name_its_button() {
    let modes = original(Clicks);
    for button in [Left, Middle, Right] {
        let released = event(Release, Some(button), 7, 0, modes);
        assert_eq!(released, plus_32(3, 8, 1));
    }
    let released = event(Release, Some(Left), 0, 0, modes);
    assert_eq!(released, Some(b"\x1b[M#!!".to_vec()));
}

#[test]
fn modifier_keys_in_the_original_encoding() {
    let modes = original(Clicks);
    for (modifiers, code) in [(SHIFT, 4), (ALT, 8), (CONTROL, 16), (ALL, 28)] {
        let pressed = encode_mouse(Press, Some(Left), modifiers, 0, 0, modes);
        assert_eq!(pressed, plus_32(code, 1, 1));
        let released = encode_mouse(Release, Some(Left), modifiers, 0, 0, modes);
        assert_eq!(released, plus_32(3 + code, 1, 1));
    }
}

#[test]
fn movement_in_the_original_encoding() {
    let modes = original(ANY_MOTION);
    // The examples of xterm: `CSI M @` with the left button held, `CSI M B`
    // with the right one.
    let dragged = event(Motion, Some(Left), 0, 0, modes);
    assert_eq!(dragged, Some(b"\x1b[M@!!".to_vec()));
    let dragged = event(Motion, Some(Right), 0, 0, modes);
    assert_eq!(dragged, Some(b"\x1b[MB!!".to_vec()));
    assert_eq!(event(Motion, None, 0, 0, modes), plus_32(35, 1, 1));
}

#[test]
fn the_original_encoding_ends_at_column_and_row_223() {
    let modes = original(Clicks);
    // Counted from 0 that is 222: 32 + 223 is the last value of a byte.
    let last = event(Press, Some(Left), 222, 222, modes);
    assert_eq!(last, csi_m(&[32, 255, 255]));
    assert_eq!(event(Press, Some(Left), 223, 0, modes), None);
    assert_eq!(event(Press, Some(Left), 0, 223, modes), None);
    assert_eq!(event(Release, Some(Left), 223, 0, modes), None);
    assert_eq!(event(Press, Some(Left), usize::MAX, 0, modes), None);
}

#[test]
fn utf8_sends_positions_beyond_127_as_characters_of_two_bytes() {
    let modes = utf8(Clicks);
    // Up to 32 + 95 = 127 the report is the same as without the mode.
    let report = event(Press, Some(Left), 94, 0, modes);
    assert_eq!(report, plus_32(0, 95, 1));
    // 32 + 96 = 128 is U+0080.
    let report = event(Press, Some(Left), 95, 0, modes);
    assert_eq!(report, csi_m(&[32, 0xc2, 0x80, 33]));
    // 32 + 223 = 255 is U+00FF.
    let report = event(Press, Some(Left), 0, 222, modes);
    assert_eq!(report, csi_m(&[32, 33, 0xc3, 0xbf]));
}

#[test]
fn utf8_ends_at_column_and_row_2015() {
    let modes = utf8(Clicks);
    // 32 + 2015 = 2047 is U+07FF, the last character of two bytes.
    let last = event(Press, Some(Left), 2014, 2014, modes);
    assert_eq!(last, csi_m(&[32, 0xdf, 0xbf, 0xdf, 0xbf]));
    assert_eq!(event(Press, Some(Left), 2015, 0, modes), None);
    assert_eq!(event(Press, Some(Left), 0, 2015, modes), None);
}

#[test]
fn sgr_is_used_when_a_caller_names_both_extensions() {
    let modes = MouseModes {
        reporting: Clicks,
        sgr: true,
        utf8: true,
    };
    let report = text(event(Press, Some(Left), 300, 0, modes));
    assert_eq!(report.as_deref(), Some("\x1b[<0;301;1M"));
}

#[test]
fn a_fresh_terminal_reports_nothing() {
    let term = Terminal::new(80, 24, 100);
    assert_eq!(term.mouse_modes(), original(Off));
    assert_eq!(term.mouse_modes(), MouseModes::default());
    let modes = term.mouse_modes();
    assert_eq!(event(Press, Some(Left), 0, 0, modes), None);
}

#[test]
fn the_terminal_knows_which_events_the_program_asked_for() {
    let mut term = Terminal::new(80, 24, 100);
    term.feed(b"\x1b[?1000h");
    assert_eq!(term.mouse_modes(), original(Clicks));
    // Each of the three modes takes the place of the one before.
    term.feed(b"\x1b[?1002h");
    assert_eq!(term.mouse_modes(), original(Drag));
    term.feed(b"\x1b[?1003h");
    assert_eq!(term.mouse_modes(), original(ANY_MOTION));
    term.feed(b"\x1b[?1003l");
    assert_eq!(term.mouse_modes(), original(Off));
}

#[test]
fn the_terminal_knows_the_encoding_the_program_asked_for() {
    let mut term = Terminal::new(80, 24, 100);
    term.feed(b"\x1b[?1002;1006h");
    assert_eq!(term.mouse_modes(), sgr(Drag));
    // The two extensions take each other's place as well.
    term.feed(b"\x1b[?1005h");
    assert_eq!(term.mouse_modes(), utf8(Drag));
    term.feed(b"\x1b[?1005l");
    assert_eq!(term.mouse_modes(), original(Drag));
}

#[test]
fn a_click_reaches_the_program_the_way_it_asked_for() {
    let mut term = Terminal::new(80, 24, 100);
    term.feed(b"\x1b[?1000h\x1b[?1006h");
    let report = text(event(Press, Some(Left), 4, 2, term.mouse_modes()));
    assert_eq!(report.as_deref(), Some("\x1b[<0;5;3M"));
}

#[test]
fn the_terminal_knows_when_a_program_took_the_whole_screen() {
    let mut term = Terminal::new(80, 24, 100);
    assert!(!term.alternate_screen());
    term.feed(b"\x1b[?1049h");
    assert!(term.alternate_screen());
    term.feed(b"\x1b[?1049l");
    assert!(!term.alternate_screen());
}

#[test]
fn a_reset_of_the_terminal_ends_reports_and_the_alternate_screen() {
    // What `reset` sends after a program died without cleaning up.
    let mut term = Terminal::new(80, 24, 100);
    term.feed(b"\x1b[?1003;1006h\x1b[?1049h");
    assert_eq!(term.mouse_modes(), sgr(ANY_MOTION));
    assert!(term.alternate_screen());

    term.feed(b"\x1bc");

    assert_eq!(term.mouse_modes(), MouseModes::default());
    assert!(!term.alternate_screen());
}

#[test]
fn the_wheel_is_wanted_as_arrow_keys_until_the_program_says_otherwise() {
    // Mode 1007 starts set, as in alacritty: a pager on the alternate
    // screen moves with the wheel without asking for it.
    let mut term = Terminal::new(80, 24, 100);
    assert!(term.alternate_scroll());
    term.feed(b"\x1b[?1007l");
    assert!(!term.alternate_scroll());
    term.feed(b"\x1b[?1007h");
    assert!(term.alternate_scroll());

    // A reset sets it again.
    term.feed(b"\x1b[?1007l\x1bc");
    assert!(term.alternate_scroll());
}
