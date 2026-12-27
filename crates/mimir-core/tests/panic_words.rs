//! A panic of the program prints where it happened and a fixed sentence,
//! never its message (`mimir_core::panic_words`; `docs/SPEC.md`, "Isolation:
//! was über ein Terminal hinaus gilt", finding I2 of the audit of the
//! isolation).
//!
//! The test starts itself once more as a child that panics three times
//! with a marker in the data, the way it really happens (a message made
//! from data, Rust's own message for a text cut inside a character, an
//! `expect` on a result that holds data), and searches everything the
//! child printed.
//!
//! Fails if `panic_words::install` does not replace the hook (take its
//! `set_hook` out), or if the hook prints the payload again.

use std::process::{Command, Stdio};

use mimir_core::panic_words::{install, SENTENCE};

/// Set for the child alone.
const CHILD: &str = "MIMIR_TEST_PANIC_CHILD";
/// Stands in the data of every panic of the child: no real content.
const MARKER: &str = "MARKER-0f4d-shown-by-a-pane";

/// What a pane might have shown: the marker, and a character of two bytes
/// at its end.
fn shown_by_a_pane() -> String {
    format!("{MARKER} é")
}

/// The child: does nothing in an ordinary run of the tests.
#[test]
fn the_child_of_the_panic_test_panics() {
    if std::env::var_os(CHILD).is_none() {
        return;
    }
    install();
    // A message made from data.
    let with_message = std::thread::spawn(|| panic!("{}", shown_by_a_pane()));
    assert!(with_message.join().is_err());
    // Rust's own message: a text cut inside its last character.
    let cut = std::thread::spawn(|| {
        let text = shown_by_a_pane();
        let inside = std::hint::black_box(text.len() - 1);
        let part = &text[..inside];
        std::hint::black_box(part.len())
    });
    assert!(cut.join().is_err());
    // An `expect` on a result that holds data.
    let expected = std::thread::spawn(|| {
        let read: Result<u32, String> = std::hint::black_box(Err(shown_by_a_pane()));
        read.expect("a number")
    });
    assert!(expected.join().is_err());
}

#[test]
fn a_panic_prints_its_place_and_a_fixed_sentence_and_never_what_it_said() {
    let program = std::env::current_exe().expect("the test program has a path");
    let child = Command::new(program)
        .args([
            "--exact",
            "the_child_of_the_panic_test_panics",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, "1")
        .stdin(Stdio::null())
        .output()
        .expect("the child runs");
    let mut said = String::from_utf8_lossy(&child.stdout).into_owned();
    said.push_str(&String::from_utf8_lossy(&child.stderr));

    assert!(child.status.success(), "the child did not end well");
    assert!(!said.contains(MARKER), "a panic printed what it was about");
    assert_eq!(said.matches(SENTENCE).count(), 3, "one sentence a panic");
    // The place in the source, here this file.
    assert!(said.contains("panic_words.rs:"), "no panic said where");
    // Nothing of the standard hook: no thread, no hint at a backtrace.
    assert!(!said.contains("panicked at"));
    assert!(!said.contains("RUST_BACKTRACE"));
}
