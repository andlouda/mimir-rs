//! Text and Enter for the agent at the terminal of a pane, asked of the core
//! over real processes (`docs/SPEC.md`, "Text und Enter an einen Agenten";
//! findings H1 and M1 of the review of `w-auto6`). The agents here are other
//! programs under the name of one: what is tested is what the core proves
//! and writes, not the agent.

use super::agent_in_front::{front_becomes, Named, KEYS};
use super::*;
use mimir_proto::InFront;

/// The program asks for the paste marks, as an agent does.
const MARKS: &str = r"printf '\033[?2004h'";
/// What a terminal sends around pasted text.
const PASTE_BEGINS: &str = "\u{1b}[200~";
const PASTE_ENDS: &str = "\u{1b}[201~";

async fn talk(core: &Core, pane: PaneId, text: Option<&str>, enter: bool) -> Response {
    core.request(Request::TalkTo {
        pane,
        text: text.map(str::to_owned),
        enter,
    })
    .await
}

fn says(response: &Response, words: &str) -> bool {
    matches!(response, Response::Error { message, .. } if message.contains(words))
}

/// The same call until the pane has seen its program ask for the marks: a
/// call before that sends nothing, so it can be made again.
async fn talk_once_marked(core: &Core, pane: PaneId, text: &str, enter: bool) -> Response {
    let mut last = Response::Done;
    for _ in 0..50 {
        last = talk(core, pane, Some(text), enter).await;
        if !says(&last, "does not take pasted text") {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    last
}

/// The production change this fails for: the text going in as keys, the
/// Enter going in the same piece as the text, or before the text was read.
/// The "agent" reads exactly what a pasted `hello` and one Enter are, and
/// writes it down.
#[tokio::test]
async fn the_text_is_pasted_and_the_enter_follows_alone_once_it_was_read() {
    let (core, mut events) = start();
    let agent = Named::codex("/usr/bin/head");
    let read = agent.beside("read");
    let wanted = format!("{PASTE_BEGINS}hello{PASTE_ENDS}\r");
    let script = format!(
        "{KEYS}; {MARKS}; exec {} -c {} > {}",
        agent.path(),
        wanted.len(),
        read.display()
    );
    let pane = open(&core, &script).await;
    front_becomes(&core, pane, |front| matches!(front, InFront::Agent(_))).await;

    let answer = talk_once_marked(&core, pane, "hello", true).await;
    assert_eq!(answer, Response::Done, "{answer:?}");
    // The program has read all it waited for, and ends.
    let mut got = Vec::new();
    for _ in 0..100 {
        got = std::fs::read(&read).unwrap_or_default();
        if got.len() >= wanted.len() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(String::from_utf8_lossy(&got), wanted);
    drop(events.try_recv());
    core.stop().await;
}

/// Finding M1. The production change this fails for: an Enter behind a text
/// nobody has read. The "agent" is alive, alone at the terminal, and never
/// reads: what is typed would wait for whoever comes next.
#[tokio::test]
async fn no_enter_follows_a_text_the_agent_did_not_read() {
    let (core, mut events) = start();
    let agent = Named::codex("/bin/sleep");
    let script = format!("{KEYS}; {MARKS}; exec {} 30", agent.path());
    let pane = open(&core, &script).await;
    front_becomes(&core, pane, |front| matches!(front, InFront::Agent(_))).await;

    let answer = talk_once_marked(&core, pane, "hello", true).await;
    assert!(says(&answer, "did not read it in time"), "{answer:?}");
    // And a lone Enter behind it is held back the same way.
    let enter = talk(&core, pane, None, true).await;
    assert!(says(&enter, "did not read it in time"), "{enter:?}");
    drop(events.try_recv());
    core.stop().await;
}

/// The production change this fails for: the core writing on anything but
/// its own proof of an agent, whoever let the call through.
#[tokio::test]
async fn nothing_is_sent_where_no_agent_is_proven() {
    let (core, mut events) = start();
    for script in [
        // A shell, which would run what an Enter ends.
        "exec sh -i",
        // A program that does not read, with the keys of an agent.
        "stty raw -echo; exec sleep 30",
    ] {
        let pane = open(&core, script).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        for (text, enter) in [(Some("echo hello"), true), (None, true), (Some("x"), false)] {
            let answer = talk(&core, pane, text, enter).await;
            assert!(
                says(&answer, "no agent program is proven"),
                "{script}: {answer:?}"
            );
        }
    }
    let unknown = talk(&core, PaneId(9999), None, true).await;
    assert!(is_error(&unknown, ErrorCode::UnknownPane), "{unknown:?}");
    drop(events.try_recv());
    core.stop().await;
}

/// Finding H1. The production change this fails for: a text with an Enter
/// in it, or with anything that steers a terminal, being written at all.
#[tokio::test]
async fn a_text_with_an_enter_or_a_control_character_in_it_is_refused() {
    let (core, mut events) = start();
    let agent = Named::codex("/bin/sleep");
    let script = format!("{KEYS}; {MARKS}; exec {} 30", agent.path());
    let pane = open(&core, &script).await;
    front_becomes(&core, pane, |front| matches!(front, InFront::Agent(_))).await;
    let long = "x".repeat(mimir_proto::MOST_TEXT_FOR_AN_AGENT + 1);
    for text in [
        "exit\rsudo true",
        "trailing\r",
        "\u{1b}[201~",
        "bell\u{7}",
        "",
        long.as_str(),
    ] {
        let answer = talk(&core, pane, Some(text), true).await;
        assert!(
            is_error(&answer, ErrorCode::Invalid),
            "{text:?}: {answer:?}"
        );
    }
    drop(events.try_recv());
    core.stop().await;
}

/// Finding M5. The production change this fails for: a second text for the
/// same pane going in while the first still waits for its Enter.
#[tokio::test]
async fn one_text_at_a_time_for_a_pane() {
    let (core, mut events) = start();
    let agent = Named::codex("/bin/sleep");
    let script = format!("{KEYS}; {MARKS}; exec {} 30", agent.path());
    let pane = open(&core, &script).await;
    front_becomes(&core, pane, |front| matches!(front, InFront::Agent(_))).await;
    // The first waits for an agent that never reads.
    let first = talk_once_marked(&core, pane, "one", false).await;
    assert_eq!(first, Response::Done, "{first:?}");
    let (slow, fast) = tokio::join!(talk(&core, pane, None, true), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        talk(&core, pane, Some("two"), true).await
    });
    assert!(says(&slow, "did not read it in time"), "{slow:?}");
    assert!(is_error(&fast, ErrorCode::Busy), "{fast:?}");
    drop(events.try_recv());
    core.stop().await;
}
