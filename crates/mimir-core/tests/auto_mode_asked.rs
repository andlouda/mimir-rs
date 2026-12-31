//! A command of the hard list in a pane in auto mode does not hold its
//! client up (`docs/SPEC.md`, "Automodus eines Panes", "Ein Befehl der
//! festen Liste hält niemanden auf"): it is refused as asked at once, and the
//! user's yes is for one run of exactly that line.

use std::sync::atomic::Ordering;
use std::time::Duration;

use mimir_core::access::{
    DeveloperMode, PaneSite, ANSWERED_BEFORE, ANSWER_LASTS, MOST_ASKED_OF_A_CLIENT,
    QUESTION_ALLOWED, QUESTION_REFUSED,
};
use mimir_core::audit::AuditOutcome;
use mimir_core::limits::MachineItem;
use mimir_proto::control::{RefusalCode, ServerMessage, Tool};

#[path = "support/swept_gate.rs"]
mod swept_gate;

use swept_gate::{swept, Swept};

const PANE: u64 = 1;
const OTHER: u64 = 2;
/// The connection of the client.
const CLIENT: u64 = 7;
const PROJECT: &str = "/home/dev/project";
/// One of the hard list.
const HARD: &str = "sudo apt upgrade";

fn auto(swept: &Swept, pane: u64) {
    *swept.window.stands.lock().unwrap() = Some(PROJECT.to_owned());
    assert!(swept
        .gate
        .set_auto_mode_unticketed(pane, PaneSite::Local, true));
}

async fn run_as(swept: &Swept, connection: u64, pane: u64, command: &str) -> ServerMessage {
    let tool = Tool::RunCommand {
        pane,
        command: command.to_owned(),
    };
    // Never a call that waits for the user.
    tokio::time::timeout(Duration::from_secs(10), swept.call_on(connection, tool))
        .await
        .expect("answered at once")
}

async fn run(swept: &Swept, command: &str) -> ServerMessage {
    run_as(swept, CLIENT, PANE, command).await
}

fn code(answer: &ServerMessage) -> Option<RefusalCode> {
    match answer {
        ServerMessage::Refused { code, .. } => Some(*code),
        _ => None,
    }
}

fn is_done(answer: &ServerMessage) -> bool {
    matches!(answer, ServerMessage::Done { .. })
}

fn carried(swept: &Swept) -> usize {
    swept.window.carried.lock().unwrap().len()
}

fn questions(swept: &Swept) -> usize {
    swept.window.asked.lock().unwrap().len()
}

/// Waits until the log has so many entries with this word: the answer of the
/// user is heard on a task of its own. A moment more, for what stands behind
/// the entry.
async fn heard(swept: &Swept, word: &str, times: usize) {
    for _ in 0..400 {
        let is_there = {
            let log = swept.log.0.lock().unwrap();
            log.iter().filter(|entry| entry.tool == word).count() >= times
        };
        if is_there {
            tokio::time::sleep(Duration::from_millis(50)).await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("{word} was not heard {times} times");
}

/// A pane in auto mode in which the user has just said yes to [`HARD`].
async fn allowed() -> Swept {
    let swept = swept();
    auto(&swept, PANE);
    assert_eq!(code(&run(&swept, HARD).await), Some(RefusalCode::Asked));
    heard(&swept, QUESTION_ALLOWED, 1).await;
    swept
}

/// The production change this fails for: the call waiting, running before the
/// yes, not running after it, running twice, or any of it missing in the log.
#[tokio::test]
async fn a_yes_is_for_one_run_of_that_line() {
    let swept = swept();
    auto(&swept, PANE);
    let first = run(&swept, HARD).await;
    let ServerMessage::Refused { code, message, .. } = &first else {
        panic!("{first:?}");
    };
    assert_eq!(*code, RefusalCode::Asked);
    assert!(
        message.contains("Call again with the same line"),
        "{message}"
    );
    assert!(
        message.contains("runs as another user"),
        "it says why: {message}"
    );
    assert!(
        message.chars().count() <= 200,
        "a client is handed it whole"
    );
    assert_eq!(carried(&swept), 0, "nothing ran");
    heard(&swept, QUESTION_ALLOWED, 1).await;
    assert_eq!(carried(&swept), 0, "the yes alone runs nothing");

    let second = run(&swept, HARD).await;
    assert!(is_done(&second), "{second:?}");
    assert_eq!((carried(&swept), questions(&swept)), (1, 1));
    {
        let log = swept.log.0.lock().unwrap();
        let commands: Vec<_> = log
            .iter()
            .filter(|entry| entry.tool == "run_command")
            .map(|entry| (entry.outcome, entry.allowed_by.clone()))
            .collect();
        let before = Some(ANSWERED_BEFORE.to_owned());
        assert_eq!(
            commands,
            [
                (AuditOutcome::Allowed, None),
                (AuditOutcome::Refused(RefusalCode::Asked), None),
                (AuditOutcome::Allowed, before.clone()),
                (AuditOutcome::Done, before),
            ]
        );
    }

    // Used up: the third call asks anew. The question is put by a task of its
    // own, behind the answer: it is there once its answer is heard.
    assert_eq!(
        self::code(&run(&swept, HARD).await),
        Some(RefusalCode::Asked)
    );
    heard(&swept, QUESTION_ALLOWED, 2).await;
    assert_eq!((carried(&swept), questions(&swept)), (1, 2));
}

/// The production change this fails for: a yes covering another line, pane or
/// client.
#[tokio::test]
async fn a_yes_covers_no_other_line_pane_or_client() {
    let swept = allowed().await;
    auto(&swept, OTHER);
    swept.window.says_nothing.store(true, Ordering::SeqCst);
    for (connection, pane, command) in [
        (CLIENT, PANE, "sudo apt upgrade "),
        (CLIENT, OTHER, HARD),
        (CLIENT + 1, PANE, HARD),
    ] {
        let answer = run_as(&swept, connection, pane, command).await;
        assert_eq!(
            code(&answer),
            Some(RefusalCode::Asked),
            "{connection} {pane} {command:?}: {answer:?}"
        );
    }
    assert_eq!(carried(&swept), 0);
    assert!(is_done(&run(&swept, HARD).await), "it is still there");
}

/// The production change this fails for: a yes outliving its time, the end of
/// auto mode, an isolation, anything the user takes away, a no to another
/// question in the pane, the client, or the directory it was given in.
#[tokio::test]
async fn a_yes_is_void_with_every_no_and_after_its_time() {
    for what in [
        "time",
        "clock set back",
        "off",
        "isolated",
        "approvals",
        "a no",
        "client gone",
        "directory",
    ] {
        let swept = allowed().await;
        let gate = &swept.gate;
        match what {
            "time" => {
                let lasts = u64::try_from(ANSWER_LASTS.as_millis()).unwrap();
                swept.now.fetch_add(lasts, Ordering::SeqCst);
            }
            "clock set back" => {
                swept.now.fetch_sub(1, Ordering::SeqCst);
            }
            "off" => {
                gate.set_auto_mode(PANE, PaneSite::Local, false);
                auto(&swept, PANE);
            }
            "isolated" => {
                gate.set_isolated(PANE, true);
                gate.set_isolated_unticketed(PANE, false);
                auto(&swept, PANE);
            }
            "approvals" => {
                gate.set_developer_unticketed(DeveloperMode {
                    on: false,
                    ssh: false,
                    off_at_start: true,
                });
            }
            "a no" => {
                swept.window.says_no.store(true, Ordering::SeqCst);
                run(&swept, "sudo reboot").await;
                heard(&swept, QUESTION_REFUSED, 1).await;
                swept.window.says_no.store(false, Ordering::SeqCst);
            }
            "client gone" => {
                use mimir_core::access::Service;
                gate.left(CLIENT);
            }
            _ => *swept.window.stands.lock().unwrap() = Some("/home/dev/project/x".to_owned()),
        }
        swept.window.says_nothing.store(true, Ordering::SeqCst);
        let answer = run(&swept, HARD).await;
        assert!(!is_done(&answer), "{what}: {answer:?}");
        assert_eq!(carried(&swept), 0, "{what}");
    }
}

/// The production change this fails for: a no between the decision and the
/// sending not holding, as for a command auto mode itself lets through.
#[tokio::test]
async fn a_no_right_before_it_is_sent_holds() {
    let swept = allowed().await;
    let gate = swept.gate.clone();
    *swept.window.meanwhile.lock().unwrap() = Some((
        1,
        Box::new(move || {
            gate.set_auto_mode(PANE, PaneSite::Local, false);
        }),
    ));
    let answer = run(&swept, HARD).await;
    assert_eq!(code(&answer), Some(RefusalCode::Invalid), "{answer:?}");
    assert_eq!(carried(&swept), 0);
}

/// The production change this fails for: a no running anything, not being in
/// the log, or being asked again at once.
#[tokio::test]
async fn a_no_runs_nothing_and_is_not_asked_again_at_once() {
    let swept = swept();
    auto(&swept, PANE);
    swept.window.says_no.store(true, Ordering::SeqCst);
    assert_eq!(code(&run(&swept, HARD).await), Some(RefusalCode::Asked));
    heard(&swept, QUESTION_REFUSED, 1).await;
    assert_eq!(
        code(&run(&swept, HARD).await),
        Some(RefusalCode::RateLimited)
    );
    assert_eq!((carried(&swept), questions(&swept)), (0, 1));
}

/// The production change this fails for: a second question for a line that is
/// before the user, more questions of one client than its share, or one that
/// stays in the window when auto mode ends or the client goes.
#[tokio::test]
async fn questions_that_stand_are_few_and_go_with_what_they_are_about() {
    let swept = swept();
    auto(&swept, PANE);
    let standing = || swept.window.standing.load(Ordering::SeqCst);
    let settled = |wanted: usize| async move {
        for _ in 0..400 {
            if standing() == wanted {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("{} stand, not {wanted}", standing());
    };
    swept.window.says_nothing.store(true, Ordering::SeqCst);
    for _ in 0..3 {
        assert_eq!(code(&run(&swept, HARD).await), Some(RefusalCode::Asked));
    }
    settled(1).await;
    for more in 1..MOST_ASKED_OF_A_CLIENT {
        let command = format!("sudo ls {more}");
        assert_eq!(code(&run(&swept, &command).await), Some(RefusalCode::Asked));
    }
    let one_too_many = run(&swept, "sudo ls more").await;
    assert_eq!(code(&one_too_many), Some(RefusalCode::RateLimited));
    settled(MOST_ASKED_OF_A_CLIENT).await;
    // What needs no question goes on meanwhile.
    assert!(is_done(&run(&swept, "cargo build").await));

    swept.gate.set_auto_mode(PANE, PaneSite::Local, false);
    settled(0).await;

    auto(&swept, PANE);
    assert_eq!(code(&run(&swept, HARD).await), Some(RefusalCode::Asked));
    settled(1).await;
    {
        use mimir_core::access::Service;
        swept.gate.left(CLIENT);
    }
    settled(0).await;
}

/// The production change this fails for: a call in a pane without auto mode,
/// or while the approvals rest, being answered before the user has answered.
#[tokio::test]
async fn everywhere_else_a_call_waits_for_its_answer() {
    let swept = swept();
    assert!(is_done(&run(&swept, HARD).await), "asked, and yes");
    auto(&swept, PANE);
    swept.gate.take_on_machine(&[MachineItem::Standing]);
    assert!(is_done(&run(&swept, HARD).await), "asked, and yes");
    assert_eq!(questions(&swept), 2);
}

/// Finding L1 of the review of `cee393bc`. The production change this fails
/// for: a yes outliving another command in its pane, after which the same line
/// can do something else.
#[tokio::test]
async fn a_yes_is_void_once_something_else_ran_in_the_pane() {
    for other in ["ls", "cargo build"] {
        let swept = allowed().await;
        assert!(is_done(&run(&swept, other).await), "{other}");
        swept.window.says_nothing.store(true, Ordering::SeqCst);
        let answer = run(&swept, HARD).await;
        assert_eq!(code(&answer), Some(RefusalCode::Asked), "{answer:?}");
        assert_eq!(carried(&swept), 1, "only {other} ran");
    }
    // In another pane it changes nothing for this one.
    let swept = allowed().await;
    auto(&swept, OTHER);
    assert!(is_done(&run_as(&swept, CLIENT, OTHER, "ls").await));
    assert!(is_done(&run(&swept, HARD).await));
}

/// The production change this fails for: a yes being kept where nobody can
/// say in which directory the line would run: two unknown ones counted as the
/// same. The call waits for its answer there instead.
#[tokio::test]
async fn without_a_known_directory_no_yes_is_kept() {
    let swept = swept();
    auto(&swept, PANE);
    *swept.window.stands.lock().unwrap() = None;
    assert!(is_done(&run(&swept, HARD).await), "asked, and yes");
    assert!(is_done(&run(&swept, HARD).await), "asked anew, and yes");
    assert_eq!(questions(&swept), 2);

    // Known at the question and unknown at the call: void.
    let swept = allowed().await;
    *swept.window.stands.lock().unwrap() = None;
    swept.window.says_no.store(true, Ordering::SeqCst);
    assert!(!is_done(&run(&swept, HARD).await));
    assert_eq!(carried(&swept), 0);
}
