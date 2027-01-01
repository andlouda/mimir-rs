//! The book of the held calls and who may answer them (`docs/SPEC.md`,
//! "Mimir fragt im eigenen Fenster: halten statt fragen").

use super::*;
use crate::guard::{Held, HELD_WHYS};

const PATIENCE: Duration = Duration::from_secs(300);

fn bash(command: &str) -> Call {
    Call {
        tool: "Bash",
        fields: vec![("command", command.to_owned())],
    }
}

/// A question about `rm -rf build` in this pane.
fn put(pane: u64, only_user: bool) -> Put {
    Put::of(
        &bash("rm -rf build"),
        PaneId(pane),
        "rm",
        only_user,
        PATIENCE,
    )
}

/// A client that runs in this pane.
fn client(pane: u64) -> Source {
    Source::Client {
        own_pane: Some(PaneId(pane)),
    }
}

/// The production change this fails for: two questions sharing a number, an
/// answer to one ending the other, or a second answer counting.
#[tokio::test]
async fn two_questions_at_once_keep_their_numbers_and_their_answers() {
    let mut book = HeldCalls::default();
    let now = Instant::now();
    let first = book.put(put(3, false), now).unwrap();
    let second = book.put(put(3, false), now).unwrap();
    assert_ne!(first.question, second.question);
    assert_eq!(book.of_pane(PaneId(3)), [first.question, second.question]);

    let said = answered(&mut book, second.question, None, false, Source::User);
    assert_eq!(said, HeldOutcome::Answered);
    assert_eq!(second.answer.await, Ok(Ended::No(Who::User)));
    // The other one stands, and is answered for itself.
    assert_eq!(book.of_pane(PaneId(3)), [first.question]);
    let said = answered(&mut book, first.question, None, true, Source::User);
    assert_eq!(said, HeldOutcome::Answered);
    assert_eq!(first.answer.await, Ok(Ended::Yes(Who::User)));
    // What is answered is gone: nothing answers it a second time.
    for question in [first.question, second.question, 99] {
        let again = answered(&mut book, question, None, true, Source::User);
        assert_eq!(again, HeldOutcome::Gone);
    }
    // A number is never used again.
    let third = book.put(put(3, false), now).unwrap();
    assert!(third.question > second.question);
}

/// The production change this fails for: an AI client answering a call of
/// its own pane, or one whose pane nobody proved answering at all.
#[tokio::test]
async fn a_client_never_answers_for_itself() {
    let mut book = HeldCalls::default();
    let mut waiting = book.put(put(3, false), Instant::now()).unwrap();
    for yes in [true, false] {
        let own = answered(&mut book, waiting.question, None, yes, client(3));
        assert_eq!(own, HeldOutcome::OwnCall, "{yes}");
        let nowhere = Source::Client { own_pane: None };
        let unplaced = answered(&mut book, waiting.question, None, yes, nowhere);
        assert_eq!(unplaced, HeldOutcome::ClientNotPlaced, "{yes}");
    }
    // Nothing of it reached the hook, and the question stands.
    assert!(waiting.answer.try_recv().is_err());
    assert_eq!(book.len(), 1);
    // A client in another pane may.
    let other = answered(&mut book, waiting.question, None, true, client(4));
    assert_eq!(other, HeldOutcome::Answered);
    assert_eq!(waiting.answer.await, Ok(Ended::Yes(Who::Client)));
}

/// The production change this fails for: a client saying yes to a question
/// that is kept for the user; or its no not being welcome.
#[tokio::test]
async fn a_question_kept_for_the_user_takes_no_yes_of_a_client() {
    let mut book = HeldCalls::default();
    let mut waiting = book.put(put(3, true), Instant::now()).unwrap();
    let yes = answered(&mut book, waiting.question, None, true, client(4));
    assert_eq!(yes, HeldOutcome::OnlyUser);
    assert!(waiting.answer.try_recv().is_err());
    assert_eq!(book.len(), 1);
    let no = answered(&mut book, waiting.question, None, false, client(4));
    assert_eq!(no, HeldOutcome::Answered);
    assert_eq!(waiting.answer.await, Ok(Ended::No(Who::Client)));

    // The user may say yes to it.
    let waiting = book.put(put(3, true), Instant::now()).unwrap();
    let yes = answered(&mut book, waiting.question, None, true, Source::User);
    assert_eq!(yes, HeldOutcome::Answered);
    assert_eq!(waiting.answer.await, Ok(Ended::Yes(Who::User)));
}

/// The production change this fails for: an answer that names one pane
/// ending a question of another.
#[tokio::test]
async fn an_answer_counts_only_for_a_question_of_the_pane_it_names() {
    let mut book = HeldCalls::default();
    let mut waiting = book.put(put(3, false), Instant::now()).unwrap();
    let named = Some(PaneId(5));
    let wrong = answered(&mut book, waiting.question, named, true, client(4));
    assert_eq!(wrong, HeldOutcome::OtherPane);
    assert!(waiting.answer.try_recv().is_err());
    let named = Some(PaneId(3));
    let right = answered(&mut book, waiting.question, named, true, client(4));
    assert_eq!(right, HeldOutcome::Answered);
}

/// The production change this fails for: more calls held than may be, of
/// one pane or of all; or a hook that is gone keeping its place.
#[test]
fn the_book_takes_no_more_than_its_bounds() {
    let mut book = HeldCalls::default();
    let now = Instant::now();
    let mut kept = Vec::new();
    for _ in 0..MAX_HELD_OF_A_PANE {
        kept.push(book.put(put(3, false), now).unwrap());
    }
    assert_eq!(book.put(put(3, false), now).err(), Some("busy"));
    // Another pane has room of its own, up to the bound of all.
    let mut pane = 4;
    while book.len() < MAX_HELD {
        for _ in 0..MAX_HELD_OF_A_PANE {
            if book.len() < MAX_HELD {
                kept.push(book.put(put(pane, false), now).unwrap());
            }
        }
        pane += 1;
    }
    assert_eq!(book.put(put(99, false), now).err(), Some("busy"));
    // A hook that went let go of its question: its place is free.
    drop(kept.pop());
    let again = book.put(put(99, false), now);
    assert!(again.is_ok());
    assert_eq!(book.len(), MAX_HELD);
}

/// The production change this fails for: an ending told to the hook twice,
/// or an ending after the first one counting.
#[tokio::test]
async fn a_question_ends_once() {
    let mut book = HeldCalls::default();
    let waiting = book.put(put(3, false), Instant::now()).unwrap();
    assert!(book.end(waiting.question, Ended::Without(Unanswered::Time)));
    assert!(!book.end(waiting.question, Ended::Yes(Who::User)));
    let late = answered(&mut book, waiting.question, None, true, Source::User);
    assert_eq!(late, HeldOutcome::Gone);
    assert_eq!(waiting.answer.await, Ok(Ended::Without(Unanswered::Time)));
}

/// The production change this fails for: an ending with a word the log does
/// not take or the hook does not read, or anything but a yes of somebody
/// who may being told to the hook as a yes.
#[test]
fn every_ending_has_its_word_for_the_log_and_for_the_hook() {
    let without = [
        Unanswered::Time,
        Unanswered::HookGone,
        Unanswered::Vault,
        Unanswered::Pane,
        Unanswered::ByHand,
        Unanswered::CoreGone,
    ];
    let mut endings = vec![
        Ended::Yes(Who::User),
        Ended::Yes(Who::Client),
        Ended::No(Who::User),
        Ended::No(Who::Client),
    ];
    endings.extend(without.map(Ended::Without));
    for ended in endings {
        assert!(
            crate::audit::HELD_EVENTS.contains(&ended.word()),
            "{ended:?}"
        );
        match (ended, ended.held()) {
            (Ended::Yes(_), Held::Yes) => assert!(ended.word().contains("_yes_")),
            (Ended::Yes(_), _) | (_, Held::Yes) => panic!("{ended:?}"),
            (_, Held::No(why)) => {
                assert!(HELD_WHYS.contains(&why), "{ended:?}");
                // Answered in the terminal: nobody here knows how.
                let is_known = ended != Ended::Without(Unanswered::ByHand);
                assert_eq!(ended.word().contains("_no_"), is_known, "{ended:?}");
            }
        }
    }
}

/// The production change this fails for: the window being shown a text cut
/// inside a character, more than the bound, or a cut one without the word
/// that it is cut.
#[test]
fn the_text_of_a_call_is_shown_whole_up_to_its_bound() {
    let whole = put(3, false);
    assert_eq!(whole.what, "rm -rf build");
    assert!(!whole.cut);
    let long = format!("echo {}", "ä".repeat(MAX_SHOWN));
    let cut = Put::of(&bash(&long), PaneId(3), "rm", false, PATIENCE);
    assert!(cut.cut);
    assert!(cut.what.len() <= MAX_SHOWN);
    assert!(long.starts_with(&cut.what));
    // Every judged field of a tool with more than one, a line each.
    let glob = Call {
        tool: "Glob",
        fields: vec![
            ("pattern", "**/*.pem".to_owned()),
            ("path", "/srv".to_owned()),
        ],
    }
    .in_directory(Some("/home/dev"));
    let asked = Put::of(&glob, PaneId(3), "hidden_glob", true, PATIENCE);
    assert_eq!(asked.what, "**/*.pem\n/srv");
    assert_eq!(asked.tool, "Glob");
}

/// The production change this fails for: a locked vault, or one that is
/// gone, not ending what is held; or a run without a vault holding nothing.
#[test]
fn a_vault_that_is_there_and_not_open_waits() {
    assert!(vault_waits(SealState::Locked));
    assert!(vault_waits(SealState::Gone));
    assert!(!vault_waits(SealState::NoVault));
    assert!(!vault_waits(SealState::AfterVault));
    assert!(!vault_waits(SealState::Unreadable));
    let open = SealState::Open {
        rollback_checked: true,
    };
    assert!(!vault_waits(open));
}

/// The production change this fails for: the window being told a call
/// without its number, its pane, or how long is left.
#[test]
fn the_window_is_told_each_call_with_its_number_and_its_time() {
    let mut book = HeldCalls::default();
    let now = Instant::now();
    let first = book.put(put(3, false), now).unwrap();
    let second = book.put(put(4, true), now).unwrap();
    let told = book.told(now + Duration::from_secs(100));
    assert_eq!(told.len(), 2);
    assert_eq!(told[0].question, first.question);
    assert_eq!(told[0].pane, PaneId(3));
    assert_eq!(told[0].what.as_str(), "rm -rf build");
    assert_eq!(told[0].rule, "rm");
    assert!(!told[0].only_user);
    assert_eq!(told[0].left_ms, 200_000);
    assert_eq!(told[1].question, second.question);
    assert!(told[1].only_user);
    // Past its time nothing is left, and never less than that.
    let late = book.told(now + Duration::from_secs(1000));
    assert_eq!(late[0].left_ms, 0);
}

/// The production change this fails for: the window not being told where a
/// call runs and which of its fields nobody sees, or a client saying yes to
/// a call with such fields (finding M3 of the review of `w-ask`).
#[tokio::test]
async fn the_window_is_told_everything_a_yes_covers() {
    let mut book = HeldCalls::default();
    let now = Instant::now();
    let call = bash("rm -rf build").in_directory(Some("/home/dev/project"));
    let more = vec!["run_in_background".to_owned()];
    let put = Put::of(&call, PaneId(3), "rm", false, PATIENCE).with_more(more.clone());
    let waiting = book.put(put, now).unwrap();
    let told = book.told(now);
    assert_eq!(
        told[0].directory.as_ref().map(Said::as_str),
        Some("/home/dev/project")
    );
    assert_eq!(told[0].more, more);
    assert!(told[0].only_user);
    let yes = answered(&mut book, waiting.question, None, true, client(4));
    assert_eq!(yes, HeldOutcome::OnlyUser);
}

/// The production change this fails for: an answer that counts coming
/// without the place where its entry in the log is heard, or one that does
/// not count coming with it (finding L2 of the review of `w-ask`).
#[tokio::test]
async fn only_an_answer_that_counts_waits_for_its_entry() {
    let mut book = HeldCalls::default();
    let waiting = book.put(put(3, false), Instant::now()).unwrap();
    let (own, none) = answered_heard(&mut book, waiting.question, None, true, client(3));
    assert_eq!(own, HeldOutcome::OwnCall);
    assert!(none.is_none());
    let (said, written) = answered_heard(&mut book, waiting.question, None, true, Source::User);
    assert_eq!(said, HeldOutcome::Answered);
    // The hook server writes the entry and says so.
    waiting.written.send(true).unwrap();
    assert_eq!(
        written_outcome(written.unwrap()).await,
        HeldOutcome::Answered
    );

    // One whose hook server is gone without a word did not count.
    let waiting = book.put(put(3, false), Instant::now()).unwrap();
    let (_, written) = answered_heard(&mut book, waiting.question, None, true, Source::User);
    drop(waiting);
    assert_eq!(
        written_outcome(written.unwrap()).await,
        HeldOutcome::NotWritten
    );
}
