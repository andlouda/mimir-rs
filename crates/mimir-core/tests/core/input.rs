//! What is typed or pasted into a pane.

use super::*;

#[tokio::test]
async fn input_reaches_the_program() {
    let (core, mut events) = start();
    let script = r#"stty -echo; printf ready; read line; printf 'got:%s.' "$line""#;
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;

    let response = core
        .request(Request::Input {
            pane,
            bytes: b"abc\n".to_vec(),
        })
        .await;

    assert_eq!(response, Response::Done);
    output_until(&mut events, pane, "got:abc.").await;
}

#[tokio::test]
async fn requests_sent_without_waiting_keep_their_order() {
    let (core, mut events) = start();
    let script = r#"stty -echo; printf ready; read line; printf 'got:%s.' "$line""#;
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;

    // A client that cannot wait, like a user interface, sends and goes on.
    let mut responses = Vec::new();
    for byte in b"abcdefghijklmnopqrstuvwxyz\n" {
        responses.push(core.send(Request::Input {
            pane,
            bytes: vec![*byte],
        }));
    }

    output_until(&mut events, pane, "got:abcdefghijklmnopqrstuvwxyz.").await;
    for response in responses {
        assert_eq!(response.await, Response::Done);
    }
}

#[tokio::test]
async fn a_request_sent_after_the_core_stopped_is_answered_with_an_error() {
    let (core, _events) = start();
    let other = core.clone();
    core.stop().await;

    let response = other.send(Request::ClosePane { pane: PaneId(1) }).await;

    assert!(is_error(&response, ErrorCode::Stopped), "{response:?}");
}

#[tokio::test]
async fn a_query_of_the_program_is_answered() {
    let (core, mut events) = start();
    // Asks for the cursor position and prints the six bytes of the answer.
    let script = r"stty -echo raw; printf 'ab\033[6n'; head -c 6 | od -An -c";
    let pane = open(&core, script).await;

    let (output, _) = output_until_exit(&mut events, pane).await;

    let answer: String = output.split_whitespace().collect();
    assert!(answer.ends_with("033[1;3R"), "output: {output:?}");
}

#[tokio::test]
async fn pasted_text_goes_in_brackets_when_the_program_asked_for_them() {
    let (core, mut events) = start();
    let script = r"stty -echo raw; printf '\033[?2004hready'; head -c 20 | od -An -c";
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;

    let response = core
        .request(Request::Paste {
            pane,
            text: "one\ntwo\n".into(),
            confirmed: false,
        })
        .await;

    assert_eq!(response, Response::Done);
    let (output, _) = output_until_exit(&mut events, pane).await;
    let received: String = output.split_whitespace().collect();
    assert_eq!(received, r"033[200~one\rtwo\r033[201~");
}

/// Text a client writes where the gate let it through because the program
/// takes pasted text (owner's decision D5): between the marks, or not at
/// all. A program that has not asked for the marks gets nothing, never the
/// text as keys.
#[tokio::test]
async fn text_that_may_only_be_pasted_goes_in_brackets_or_not_at_all() {
    let (core, mut events) = start();
    let script = r"stty -echo raw; printf '\033[?2004hready'; head -c 15 | od -An -c";
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;
    let response = core
        .request(Request::PasteAsText {
            pane,
            text: "yes".into(),
        })
        .await;
    assert_eq!(response, Response::Done);
    let (output, _) = output_until_exit(&mut events, pane).await;
    let received: String = output.split_whitespace().collect();
    assert_eq!(received, r"033[200~yes033[201~");

    // Without the marks asked for: refused, and nothing reaches the
    // program but what is typed after.
    let script = "stty -echo raw; printf ready; head -c 3 | od -An -c";
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;
    let refused = core
        .request(Request::PasteAsText {
            pane,
            text: "1".into(),
        })
        .await;
    assert!(is_error(&refused, ErrorCode::Invalid), "{refused:?}");
    let typed = core
        .request(Request::Input {
            pane,
            bytes: b"xyz".to_vec(),
        })
        .await;
    assert_eq!(typed, Response::Done);
    let (output, _) = output_until_exit(&mut events, pane).await;
    let received: String = output.split_whitespace().collect();
    assert_eq!(received, "xyz", "only the typed text arrived");
}

/// Finding N8 of the fourth review: a program on the alternate screen
/// (an editor, a full-screen dialog) that asked for the marks gets no text
/// that may only be pasted either. The gate lets none through there; the
/// core refuses as well where the program switched since the gate looked.
/// Before, the text went in between the marks.
#[tokio::test]
async fn text_that_may_only_be_pasted_is_refused_on_the_alternate_screen() {
    let (core, mut events) = start();
    let script = r"stty -echo raw; printf '\033[?1049h\033[?2004hready'; head -c 3 | od -An -c";
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;
    let refused = core
        .request(Request::PasteAsText {
            pane,
            text: "1".into(),
        })
        .await;
    assert!(is_error(&refused, ErrorCode::Invalid), "{refused:?}");
    let typed = core
        .request(Request::Input {
            pane,
            bytes: b"xyz".to_vec(),
        })
        .await;
    assert_eq!(typed, Response::Done);
    let (output, _) = output_until_exit(&mut events, pane).await;
    let received: String = output.split_whitespace().collect();
    assert_eq!(received, "xyz", "only the typed text arrived");
}

#[tokio::test]
async fn pasted_lines_wait_for_a_yes_when_the_program_has_no_brackets() {
    let (core, mut events) = start();
    let script = "stty -echo raw; printf ready; head -c 7 | od -An -c";
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;

    let held_back = core
        .request(Request::Paste {
            pane,
            text: "AAA\nBBB".into(),
            confirmed: false,
        })
        .await;
    let confirmed = core
        .request(Request::Paste {
            pane,
            text: "one\ntwo".into(),
            confirmed: true,
        })
        .await;

    assert_eq!(held_back, Response::PasteNeedsConfirmation);
    assert_eq!(confirmed, Response::Done);
    let (output, _) = output_until_exit(&mut events, pane).await;
    let received: String = output.split_whitespace().collect();
    assert_eq!(received, r"one\rtwo", "only the confirmed text arrived");
}

#[tokio::test]
async fn one_pasted_line_goes_directly_to_a_program_without_brackets() {
    let (core, mut events) = start();
    let script = "stty -echo raw; printf ready; head -c 3 | od -An -c";
    let pane = open(&core, script).await;
    output_until(&mut events, pane, "ready").await;

    let response = core
        .request(Request::Paste {
            pane,
            text: "abc".into(),
            confirmed: false,
        })
        .await;

    assert_eq!(response, Response::Done);
    output_until_exit(&mut events, pane).await;
}
