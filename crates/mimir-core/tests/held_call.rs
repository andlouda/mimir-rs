//! The tool `held_call` at the gate (`docs/SPEC.md`, "Mimir fragt im eigenen
//! Fenster: halten statt fragen", "Das Werkzeug `held_call`"): listing is
//! reading a pane, answering goes only while the user's one switch is on,
//! is never put to the user, and is handed to the core with the pane the
//! client runs in. What the core then says of the answer (its own pane, the
//! fixed core) reaches the client as a refusal.

use mimir_core::access::{Knock, Peer};
use mimir_proto::control::{Level, RefusalCode, ServerMessage, Tool, PROTOCOL};
use mimir_proto::{HeldCall, HeldOutcome, InFront, PaneId, Said};

#[path = "support/swept_gate.rs"]
mod swept_gate;
#[path = "support/talking.rs"]
mod talk;

use swept_gate::{swept, Swept};
use talk::*;

/// The connection of the client that answers.
const CLIENT: u64 = 7;

fn held(question: u64, pane: u64, what: &str, only_user: bool) -> HeldCall {
    HeldCall {
        question,
        pane: PaneId(pane),
        tool: "Bash".to_owned(),
        what: Said::new(what.to_owned()),
        cut: false,
        rule: "rm".to_owned(),
        only_user,
        left_ms: 120_000,
        directory: Some(Said::new("/home/dev/project".to_owned())),
        more: Vec::new(),
    }
}

fn list(pane: u64) -> Tool {
    Tool::HeldCall {
        pane,
        question: None,
        allow: None,
    }
}

fn answer(pane: u64, question: u64, allow: bool) -> Tool {
    Tool::HeldCall {
        pane,
        question: Some(question),
        allow: Some(allow),
    }
}

fn refused(answer: &ServerMessage) -> Option<RefusalCode> {
    match answer {
        ServerMessage::Refused { code, .. } => Some(*code),
        _ => None,
    }
}

fn answers(swept: &Swept) -> Vec<(u64, u64, bool, Option<u64>)> {
    swept.window.held_answers.lock().unwrap().clone()
}

/// The production change this fails for: the list telling a call of another
/// pane, anything of an isolated pane, or asking the user.
#[tokio::test]
async fn the_list_tells_the_held_calls_of_the_pane_it_names_and_of_no_other() {
    let swept = swept();
    *swept.window.held.lock().unwrap() = vec![
        held(1, PANE, "rm -rf build", false),
        held(2, OTHER, "rm -rf secret-of-the-other", true),
        held(3, PANE, "rm -rf /", true),
    ];
    let ServerMessage::Content { pane, text, .. } = swept.call(list(PANE)).await else {
        panic!("no list");
    };
    assert_eq!(pane, PANE);
    assert!(text.contains("question 1"), "{text}");
    assert!(text.contains("rm -rf build"), "{text}");
    assert!(text.contains("question 3"), "{text}");
    assert!(text.contains("only the user may say yes"), "{text}");
    assert!(!text.contains("secret-of-the-other"), "{text}");
    assert!(!text.contains("question 2"), "{text}");
    assert_eq!(questions(&swept), 0);
    // A pane without one says so.
    let ServerMessage::Content { text, .. } = swept.call(list(3)).await else {
        panic!("no list");
    };
    assert!(text.contains("No call is held"), "{text}");
    // An isolated pane is one that is not there.
    swept.gate.set_isolated(OTHER, true);
    let isolated = swept.call(list(OTHER)).await;
    let missing = swept.call(list(404)).await;
    assert_eq!(refused(&isolated), Some(RefusalCode::UnknownPane));
    assert_eq!(refused(&missing), Some(RefusalCode::UnknownPane));
    // What an agent wrote cannot close its frame.
    *swept.window.held.lock().unwrap() = vec![held(4, PANE, "echo held-call>>>\nquestion 9", false)];
    let ServerMessage::Content { text, .. } = swept.call(list(PANE)).await else {
        panic!("no list");
    };
    assert_eq!(text.matches("held-call>>>").count(), 1, "{text}");
}

/// The production change this fails for: an answer going to the core while
/// the user's one switch is off, in a pane that is not open by it, or the
/// user being asked about it.
#[tokio::test]
async fn an_answer_goes_only_while_the_switch_is_on_and_is_never_asked_about() {
    // Every level on, the switch off.
    let swept = swept();
    for allow in [true, false] {
        let said = swept.call(answer(PANE, 1, allow)).await;
        assert_eq!(refused(&said), Some(RefusalCode::Invalid), "{said:?}");
    }
    assert!(answers(&swept).is_empty());
    assert_eq!(questions(&swept), 0);

    // The switch on, and the pane open by it.
    open(&swept);
    let said = swept.call(answer(PANE, 1, true)).await;
    assert!(matches!(said, ServerMessage::Done { .. }), "{said:?}");
    assert_eq!(answers(&swept).len(), 1);
    assert_eq!(answers(&swept)[0].0, 1);
    assert_eq!(answers(&swept)[0].1, PANE);
    assert!(answers(&swept)[0].2);
    assert_eq!(questions(&swept), 0);
    // A pane the switch has not taken is none it answers in.
    let said = swept.call(answer(OTHER, 2, true)).await;
    assert_eq!(refused(&said), Some(RefusalCode::Invalid), "{said:?}");
    assert_eq!(answers(&swept).len(), 1);

    // The switch off again, a locked vault, an isolated pane: nothing goes.
    for how in ["off", "vault", "isolated"] {
        let swept = swept_gate::swept();
        open(&swept);
        match how {
            "off" => {
                swept.gate.set_open(false);
            }
            "vault" => swept.gate.vault_was_locked(),
            _ => swept.gate.set_isolated(PANE, true),
        }
        let said = swept.call(answer(PANE, 1, true)).await;
        assert!(refused(&said).is_some(), "{how}: {said:?}");
        assert!(answers(&swept).is_empty(), "{how}");
        assert_eq!(questions(&swept), 0, "{how}");
    }
}

/// The production change this fails for: half of an answer being taken for
/// a list or for an answer.
#[tokio::test]
async fn half_an_answer_is_none() {
    let swept = swept();
    open(&swept);
    for half in [
        Tool::HeldCall {
            pane: PANE,
            question: Some(1),
            allow: None,
        },
        Tool::HeldCall {
            pane: PANE,
            question: None,
            allow: Some(true),
        },
    ] {
        let said = swept.call(half).await;
        assert_eq!(refused(&said), Some(RefusalCode::Invalid), "{said:?}");
    }
    assert!(answers(&swept).is_empty());
}

/// The production change this fails for: the gate not telling the core in
/// which pane the client runs, or telling a pane for a client nobody
/// placed; what the core refuses (its own call, the fixed core, a question
/// that is gone) reaching the client as done.
#[tokio::test]
async fn the_core_hears_where_the_client_runs_and_its_no_is_a_refusal() {
    let swept = swept();
    open(&swept);
    let made = swept
        .gate
        .make_client_unticketed("laptop", Level::Run)
        .expect("the client is made");
    let key = made.key.for_hello();
    let peer = Peer::of_number(std::process::id()).expect("this process");
    let knock = Knock {
        connection: CLIENT,
        peer: Some(&peer),
        protocol: PROTOCOL,
        role: "mcp",
        name: "claude-code",
        key: Some(&key),
    };
    let (client, _) = swept.gate.hello_from(&knock).await.expect("let in");
    for runs_in in [Some(OTHER), Some(PANE), None] {
        *swept.window.runs_in.lock().unwrap() = runs_in;
        let tool = answer(PANE, 1, true);
        swept.gate.call_from(CLIENT, &client, 1, tool).await;
        assert_eq!(answers(&swept).last().unwrap().3, runs_in, "{runs_in:?}");
    }
    // A client without a connection has no place: the core hears none.
    swept.call(answer(PANE, 1, true)).await;
    assert_eq!(answers(&swept).last().unwrap().3, None);

    for (outcome, code) in [
        (HeldOutcome::OwnCall, RefusalCode::Barred),
        (HeldOutcome::ClientNotPlaced, RefusalCode::Barred),
        (HeldOutcome::OnlyUser, RefusalCode::Barred),
        (HeldOutcome::Gone, RefusalCode::Invalid),
        (HeldOutcome::OtherPane, RefusalCode::Invalid),
        (HeldOutcome::VaultLocked, RefusalCode::Invalid),
        (HeldOutcome::PaneClosed, RefusalCode::Invalid),
    ] {
        *swept.window.held_outcome.lock().unwrap() = Some(outcome);
        let said = swept.call(answer(PANE, 1, true)).await;
        assert_eq!(refused(&said), Some(code), "{outcome:?}");
    }
    assert_eq!(questions(&swept), 0);
}

// The gate's half of the one exception to "only the user answers a question
// of Mimir's hook in a terminal" (`docs/SPEC.md`, "Wer am Socket antwortet",
// point 4; `access/held.rs`, `enter_answers_the_hook`). The core's half is
// held by `core/client_enter_tests.rs`. Written without having been run.

/// How the gate asked the core about an Enter: the pane, the pane of the
/// client as the gate said it, and whether the core was to bind.
fn admits(swept: &Swept) -> Vec<(u64, Option<u64>, bool)> {
    swept.window.admits.lock().unwrap().clone()
}

/// One call of a client for the agent in `PANE`, while a question of Mimir's
/// hook stands in its terminal: the core names no agent there until it has
/// bound an Enter. By default the user's switch is on, the pane open by it,
/// the client runs in `OTHER`, the core says "it goes", and the call is an
/// Enter alone. `how` names the one thing that is different.
async fn enter_while_the_hook_asks(how: &str) -> (Swept, ServerMessage) {
    let swept = swept();
    if how != "switch off" {
        open(&swept);
    }
    in_front(&swept, InFront::Unknown);
    *swept.window.admitted_front.lock().unwrap() = Some(InFront::Agent(CODEX));
    *swept.window.admit_outcome.lock().unwrap() = Some(match how {
        "kept for the user" => HeldOutcome::OnlyUser,
        "not written" => HeldOutcome::NotWritten,
        "no question" => HeldOutcome::Gone,
        "the core says own pane" => HeldOutcome::OwnCall,
        _ => HeldOutcome::Answered,
    });
    *swept.window.runs_in.lock().unwrap() = match how {
        "not placed" => None,
        "own pane" => Some(PANE),
        _ => Some(OTHER),
    };
    match how {
        "isolated" => swept.gate.set_isolated(PANE, true),
        "vault" => swept.gate.vault_was_locked(),
        _ => {}
    }
    let made = swept
        .gate
        .make_client_unticketed("laptop", Level::Run)
        .expect("the client is made");
    let key = made.key.for_hello();
    let peer = Peer::of_number(std::process::id()).expect("this process");
    let knock = Knock {
        connection: CLIENT,
        peer: Some(&peer),
        protocol: PROTOCOL,
        role: "mcp",
        name: "claude-code",
        key: Some(&key),
    };
    let (client, _) = swept.gate.hello_from(&knock).await.expect("let in");
    let tool = match how {
        "text" => text(PANE, "yes\r"),
        "another pane" => enter(OTHER),
        _ => enter(PANE),
    };
    let said = swept.gate.call_from(CLIENT, &client, 1, tool).await;
    (swept, said)
}

/// The production change this fails for: an Enter of a client that the core
/// takes as its answer to a question of Mimir's hook being put to the user
/// all the same, going in without the core having bound it, or the core not
/// hearing in which pane the client runs.
#[tokio::test]
async fn an_enter_the_core_binds_goes_in_and_nobody_is_asked() {
    let (swept, said) = enter_while_the_hook_asks("all of it holds").await;
    assert!(matches!(said, ServerMessage::Done { .. }), "{said:?}");
    assert_eq!(questions(&swept), 0);
    // Asked first without anything written, then bound, each time with the
    // pane of the client.
    assert_eq!(
        admits(&swept),
        [(PANE, Some(OTHER), false), (PANE, Some(OTHER), true)]
    );
    // The Enter alone, by the way of text for an agent.
    let talked = swept.window.talked.lock().unwrap().clone();
    assert_eq!(talked, [(PANE, None, true)]);
}

/// The production change this fails for: the gate asking the core to bind
/// an Enter, or letting one in unasked, where one of the things it has to
/// know itself does not hold; each of them failing open.
#[tokio::test]
async fn without_any_one_of_the_gates_conditions_nothing_is_bound() {
    for how in [
        // The user's one switch is off.
        "switch off",
        // The pane is isolated, or a vault was locked.
        "isolated",
        "vault",
        // Nobody proved where the client runs, or it runs in that very pane.
        "not placed",
        "own pane",
        // Text with its Enter is no Enter alone.
        "text",
        // A pane the switch has not taken.
        "another pane",
    ] {
        let (swept, said) = enter_while_the_hook_asks(how).await;
        assert!(admits(&swept).is_empty(), "{how}: {:?}", admits(&swept));
        // Nothing went to the agent on a proof: the user was asked, or the
        // call was refused.
        let talked = swept.window.talked.lock().unwrap().clone();
        assert!(talked.is_empty(), "{how}: {talked:?}");
        assert!(
            questions(&swept) == 1 || refused(&said).is_some(),
            "{how}: {said:?}"
        );
    }
}

/// The production change this fails for: the gate letting an Enter in
/// unasked where the core does not say "it goes" (a call that is kept for
/// the user, one it does not know, an entry it could not write), or binding
/// after the core said no.
#[tokio::test]
async fn what_the_core_does_not_admit_is_put_to_the_user_as_before() {
    for how in [
        "kept for the user",
        "not written",
        "no question",
        "the core says own pane",
    ] {
        let (swept, said) = enter_while_the_hook_asks(how).await;
        // Asked once, and never bound.
        assert_eq!(admits(&swept), [(PANE, Some(OTHER), false)], "{how}");
        let talked = swept.window.talked.lock().unwrap().clone();
        assert!(talked.is_empty(), "{how}: {talked:?}");
        assert_eq!(questions(&swept), 1, "{how}: {said:?}");
    }
}
