//! What a host writes to the clipboard (OSC 52), through a pane
//! (docs/SPEC.md, "Schreiben in die Zwischenablage vom Host"): of several
//! writes in one piece of output only the last counts for each place, and
//! only text that keeps the rules is passed on. The audit of the terminal
//! of 24 December 2026 found these rules built and without a test.

use super::*;

/// A pane of a profile that lets its host write, with a program that says
/// nothing by itself.
fn writing_pane() -> (Pane, mpsc::Receiver<PtyEvent>) {
    let program = PtyCommand::new("/bin/sh").arg("-c").arg("exec cat");
    let (pty, events) = Pty::spawn(program, SIZE).unwrap();
    let mut pane = pane_with(Backend::Pty(pty));
    let options = mimir_term::TerminalOptions {
        scrollback: 100,
        clipboard_write: true,
    };
    pane.terminal = Terminal::with_options(80, 24, options);
    pane.clipboard_write = true;
    (pane, events)
}

/// The writes the pane passes on to the client: whether to the primary
/// selection, and the text.
fn written(pane: &Pane) -> Vec<(bool, String)> {
    pane.outbox
        .iter()
        .filter_map(|event| match event {
            Event::ClipboardWrite { primary, text, .. } => {
                Some((*primary, text.as_str().to_owned()))
            }
            _ => None,
        })
        .collect()
}

/// Fails if `Pane::apply` passes every write on: four events instead of
/// two.
#[tokio::test]
async fn of_several_writes_in_one_piece_of_output_the_last_counts_for_each_place() {
    let (mut pane, mut events) = writing_pane();
    // "one" and "two" for the clipboard, "three" and "four" for the
    // primary selection, which a host names `p` or `s`.
    let output = [
        &b"\x1b]52;c;b25l\x07"[..],
        b"\x1b]52;p;dGhyZWU=\x07",
        b"\x1b]52;c;dHdv\x07",
        b"\x1b]52;s;Zm91cg==\x07",
    ]
    .concat();

    pane.output(output, &mut events);

    assert_eq!(
        written(&pane),
        [(false, "two".to_owned()), (true, "four".to_owned())]
    );
}

/// Fails without `host_may_write` in `Pane::apply`, and if the grid took
/// bytes that are no text.
#[tokio::test]
async fn a_write_that_is_no_plain_text_is_not_passed_on() {
    let (mut pane, mut events) = writing_pane();
    // Bytes that are no UTF-8 (0xFF 0xFE), an escape sequence ("\x1b["),
    // and nothing at all.
    let output = b"\x1b]52;c;//4=\x07\x1b]52;c;G1s=\x07\x1b]52;p;\x07";

    pane.output(output.to_vec(), &mut events);

    assert_eq!(written(&pane), []);
}

/// Fails if a pane goes by its grid alone: the pane of a profile that does
/// not allow it passes nothing on, whatever its terminal reports.
#[tokio::test]
async fn a_pane_that_may_not_write_passes_nothing_on() {
    let (mut pane, mut events) = writing_pane();
    pane.clipboard_write = false;

    pane.output(b"\x1b]52;c;b25l\x07".to_vec(), &mut events);

    assert_eq!(written(&pane), []);
}
