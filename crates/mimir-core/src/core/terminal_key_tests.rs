//! The key the core presses in a terminal for a question that stands there
//! and in Mimir's window (`super::super::terminal_key`; `docs/SPEC.md`, "Wer
//! am Socket antwortet", point 4): after an answer whose entry is in the
//! log, for exactly the call that was answered, and never where the core
//! cannot say which dialog is in front. Every condition on its own, each
//! failing closed: no key, and the terminal is answered by hand. Through a
//! real core, with the panes of `talk_to_tests.rs`, whose program writes
//! down every byte it is given.

use mimir_proto::HeldCall;

use super::*;
use crate::core::held_calls::{Ended, Put, Unanswered, Waiting};
use crate::core::terminal_key::{TerminalAnswers, ANSWER_HOLDS, KEY_WORD};
use crate::guard::Call;

const ENTER: char = '\r';
const ESCAPE: char = '\u{1b}';

impl Setup {
    /// The hook of the pane does not hold `rm -rf build`, which Claude Code
    /// calls `call`: the same question goes into the window, the call
    /// begins, and the hook says that it asks in the terminal. Gives what
    /// the hook server keeps of the question.
    async fn asks_in_the_terminal(&self, call: &str) -> Waiting {
        let asked = Call {
            tool: "Bash",
            fields: vec![("command", "rm -rf build".to_owned())],
        };
        let put = Put::of(&asked, self.pane, "rm", false, Duration::from_secs(30))
            .in_terminal(call.to_owned());
        let waiting = self.link().hold(put).await.expect("a question");
        self.hook(E::PreToolUse, Some(call)).await;
        self.hook_asked_about(call).await;
        waiting
    }

    /// The same of a call of this subagent.
    async fn a_subagent_asks_in_the_terminal(&self, agent: &str, call: &str) -> Waiting {
        let asked = Call {
            tool: "Bash",
            fields: vec![("command", "rm -rf build".to_owned())],
        };
        let put = Put::of(&asked, self.pane, "rm", false, Duration::from_secs(30))
            .in_terminal(call.to_owned());
        let waiting = self.link().hold(put).await.expect("a question");
        self.of_a_subagent(agent, E::PreToolUse, Some(call)).await;
        self.hook_asked_about(call).await;
        waiting
    }

    /// The agent works on a prompt of the user's: what stood in its input line
    /// went off with it.
    async fn is_at_work(&self) {
        self.hook(E::SessionStart, None).await;
        self.user_prompts().await;
    }

    async fn key_arrives(&self, key: char) {
        self.keys_arrive(key, 1).await;
    }

    async fn keys_arrive(&self, key: char, count: usize) {
        for _ in 0..500 {
            if self.typed(key) >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no key went in");
    }

    /// Whether the window says of its one question that it has to be answered by
    /// hand.
    async fn is_by_hand(&self) -> bool {
        let told = self.questions().await;
        assert_eq!(told.len(), 1, "{told:?}");
        told[0].by_hand
    }

    /// The agent tells that its dialog about this call stands.
    async fn dialog_stands(&self, call: &str) {
        self.hook(E::PermissionRequest, Some(call)).await;
    }

    /// The questions that stand in the window. Also: everything the core
    /// was told before this is done with.
    async fn questions(&self) -> Vec<HeldCall> {
        match self.core.request(Request::HeldCalls {}).await {
            Response::HeldCalls { calls } => calls,
            other => panic!("no list of held calls: {other:?}"),
        }
    }

    /// The question about this call was answered in Mimir, and the entry of
    /// the answer is in the log: what the hook server tells the core then.
    async fn answered_in_mimir(&self, call: &str, yes: bool) {
        let link = self.link();
        link.terminal_answered(self.pane, call.to_owned(), yes)
            .await;
        self.questions().await;
        // What the core typed reaches the program of the pane behind it.
        tokio::time::sleep(Duration::from_millis(150)).await;
    }

    /// How often this key was typed into the pane: beside the marks of the text
    /// it began with.
    fn typed(&self, key: char) -> usize {
        let read = read(&self.read);
        let read = read.replace("\u{1b}[200~", "");
        // And beside the Enter that sent that text off ([`Setup::is_at_work`]).
        let read = read.replace(&format!("{PASTE_ENDS}\r"), "");
        read.matches(key).count()
    }

    /// How many entries say that the core pressed a key.
    fn keys_logged(&self) -> usize {
        let Ok(files) = std::fs::read_dir(self._place.path().join("audit/hooks")) else {
            return 0;
        };
        files
            .flatten()
            .map(|file| read(&file.path()).matches(KEY_WORD).count())
            .sum()
    }

    /// The core pressed nothing in the pane.
    async fn no_key(&self, why: &str) {
        self.questions().await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(self.typed(ENTER) + self.typed(ESCAPE), 0, "{why}");
    }
}

/// The production change this fails for: a yes that is in the log not
/// pressing the confirming key, pressing it more than once, a no pressing
/// anything but the refusing key, or the key not being written down.
#[tokio::test]
async fn an_answer_in_mimir_presses_its_one_key_in_the_terminal() {
    let setup = Setup::new().await;
    setup.is_at_work().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    setup.dialog_stands("t1").await;
    setup.no_key("nobody answered").await;
    setup.answered_in_mimir("t1", true).await;
    setup.key_arrives(ENTER).await;
    // One answer, one key: a second word on the same call presses nothing.
    setup.answered_in_mimir("t1", true).await;
    setup.answered_in_mimir("t1", false).await;
    assert_eq!(setup.typed(ENTER), 1);
    assert_eq!(setup.typed(ESCAPE), 0);
    assert_eq!(setup.keys_logged(), 1);

    let setup = Setup::new().await;
    setup.is_at_work().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    setup.dialog_stands("t1").await;
    setup.answered_in_mimir("t1", false).await;
    setup.key_arrives(ESCAPE).await;
    assert_eq!(setup.typed(ESCAPE), 1);
    assert_eq!(setup.typed(ENTER), 0);
}

/// The production change this fails for: a key pressed before the agent
/// told that its dialog stands (it would go into its input line), or an
/// answer that came first never getting its key.
#[tokio::test]
async fn the_key_waits_for_the_dialog() {
    let setup = Setup::new().await;
    setup.is_at_work().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    setup.answered_in_mimir("t1", true).await;
    setup.no_key("no dialog was told").await;
    setup.dialog_stands("t1").await;
    setup.key_arrives(ENTER).await;
    assert_eq!(setup.typed(ENTER), 1);
}

/// The production change this fails for: of two dialogs that wait in one
/// terminal, a key being pressed while nobody can say which is in front,
/// although both were answered; or none once only one is left.
#[tokio::test]
async fn two_waiting_dialogs_get_no_key_until_one_is_left() {
    let setup = Setup::new().await;
    setup.is_at_work().await;
    let _first = setup.asks_in_the_terminal("t1").await;
    let _second = setup.asks_in_the_terminal("t2").await;
    setup.dialog_stands("t1").await;
    setup.answered_in_mimir("t1", true).await;
    setup.no_key("one of two answered").await;
    setup.answered_in_mimir("t2", false).await;
    setup.no_key("both answered, the order unknown").await;
    // The first is answered by hand, by a key, and the dialog of the second is
    // told.
    setup.input(Stamp::now(InputSource::User), b"\x1b").await;
    setup.hook(E::PostToolUse, Some("t1")).await;
    setup.dialog_stands("t2").await;
    setup.keys_arrive(ESCAPE, 2).await;
    assert_eq!(setup.typed(ESCAPE), 2, "the user's, and the core's");
    assert_eq!(
        setup.typed(ENTER),
        0,
        "the answer to the first pressed nothing"
    );
}

/// The production change this fails for: a key pressed for an answer to
/// another call, beside a call nobody answered or one without an id, in a
/// pane in doubt, or where the core hears no hooks.
#[tokio::test]
async fn without_any_one_of_the_conditions_no_key_is_pressed() {
    // The answer is about another call than the one that is open.
    let setup = Setup::new().await;
    setup.is_at_work().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    setup.dialog_stands("t1").await;
    setup.answered_in_mimir("t0", true).await;
    setup.no_key("an answer to another call").await;

    // Another call is open beside it that nobody answered.
    let setup = Setup::new().await;
    setup.is_at_work().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    setup.hook(E::PreToolUse, Some("t2")).await;
    setup.dialog_stands("t1").await;
    setup.answered_in_mimir("t1", true).await;
    setup.no_key("a second call nobody answered").await;

    // A call without an id is open beside it.
    let setup = Setup::new().await;
    setup.is_at_work().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    setup.hook(E::PreToolUse, None).await;
    setup.dialog_stands("t1").await;
    setup.answered_in_mimir("t1", true).await;
    setup.no_key("a call without an id").await;

    // A line of a hook was lost: what stands there is in doubt.
    let setup = Setup::new().await;
    setup.is_at_work().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    setup.dialog_stands("t1").await;
    let lost = Envelope::LocalHooksLost(Some(setup.pane));
    assert!(setup.core.envelopes.send(lost).await.is_ok());
    setup.answered_in_mimir("t1", true).await;
    setup.no_key("the pane is in doubt").await;

    // The core hears no hooks.
    let setup = Setup::with(false).await;
    setup.is_at_work().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    setup.dialog_stands("t1").await;
    setup.answered_in_mimir("t1", true).await;
    setup.no_key("nobody hears the hooks").await;
    assert_eq!(setup.keys_logged(), 0);
}

/// The production change this fails for: the window not saying with the
/// question whether the core can press its key (another call waits), a
/// second question for one call, or a question staying in the window after
/// its dialog was answered in the terminal by hand.
#[tokio::test]
async fn the_window_says_what_an_answer_does_and_loses_what_was_answered_by_hand() {
    let setup = Setup::new().await;
    setup.is_at_work().await;
    let mut first = setup.asks_in_the_terminal("t1").await;
    let told = setup.questions().await;
    assert_eq!(told.len(), 1);
    assert!(told[0].terminal && !told[0].by_hand, "{told:?}");
    // One question for one call.
    let again = Put::of(
        &Call {
            tool: "Bash",
            fields: vec![("command", "rm -rf build".to_owned())],
        },
        setup.pane,
        "rm",
        false,
        Duration::from_secs(30),
    )
    .in_terminal("t1".to_owned());
    assert_eq!(setup.link().hold(again).await.err(), Some("busy"));
    // A second one while the first waits: its key cannot be told apart.
    let _second = setup.asks_in_the_terminal("t2").await;
    let told = setup.questions().await;
    assert_eq!(told.len(), 2);
    assert!(told[1].terminal && told[1].by_hand, "{told:?}");
    assert!(told[0].by_hand, "nor that of the first now: {told:?}");

    // The first is answered in the terminal by hand: its call goes on and
    // ends, and its question leaves the window.
    setup.dialog_stands("t1").await;
    setup.input(Stamp::now(InputSource::User), b"\x1b").await;
    setup.hook(E::PostToolUse, Some("t1")).await;
    let told = setup.questions().await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(!told[0].by_hand, "it is alone again: {told:?}");
    assert_eq!(
        first.answer.try_recv(),
        Ok(Ended::Without(Unanswered::ByHand))
    );
}

/// The production change this fails for: a key pressed for a call of which
/// two words of a hook showed something else (whoever can write to the
/// socket of the hooks tells of the call with a harmless text, and the yes
/// to that text would answer the real dialog), whichever of the two came
/// first, also where the first was answered already.
#[tokio::test]
async fn two_words_that_show_something_else_of_one_call_press_no_key() {
    let other = |setup: &Setup| {
        let call = Call {
            tool: "Bash",
            fields: vec![("command", "ls".to_owned())],
        };
        Put::of(&call, setup.pane, "rm", false, Duration::from_secs(30))
            .in_terminal("t1".to_owned())
    };
    // The second word comes while the question of the first stands.
    let setup = Setup::new().await;
    setup.is_at_work().await;
    let mut first = setup.asks_in_the_terminal("t1").await;
    assert_eq!(setup.link().hold(other(&setup)).await.err(), Some("busy"));
    assert!(setup.questions().await.is_empty(), "neither is shown");
    assert_eq!(
        first.answer.try_recv(),
        Ok(Ended::Without(Unanswered::Conflict))
    );
    setup.dialog_stands("t1").await;
    setup.answered_in_mimir("t1", true).await;
    setup.no_key("two hooks, two texts").await;

    // The second word comes after the first was answered, before its key.
    let setup = Setup::new().await;
    setup.is_at_work().await;
    let _first = setup.asks_in_the_terminal("t1").await;
    setup.answered_in_mimir("t1", true).await;
    assert_eq!(setup.link().hold(other(&setup)).await.err(), Some("busy"));
    setup.dialog_stands("t1").await;
    setup.no_key("answered, then another text").await;

    // A word that was not read at all counts against the call as well.
    let setup = Setup::new().await;
    setup.is_at_work().await;
    let _first = setup.asks_in_the_terminal("t1").await;
    let link = setup.link();
    link.terminal_distrusted(setup.pane, "t1".to_owned()).await;
    assert!(setup.questions().await.is_empty());
    setup.dialog_stands("t1").await;
    setup.answered_in_mimir("t1", true).await;
    setup.no_key("a word that was not read").await;
}

/// The production change this fails for: an Enter of an AI client being let
/// through for a question that stands in the terminal, whatever was
/// answered in Mimir: the answer of a client is bound to the tool
/// `held_call`, and its key is the core's.
#[tokio::test]
async fn a_clients_own_enter_for_such_a_question_stays_the_users() {
    let setup = Setup::new().await;
    setup.works().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    setup
        .enter_is_the_users("a question of the hook stands")
        .await;
    // Answered in Mimir, the dialog not told yet: still no Enter of a client.
    setup.answered_in_mimir("t1", true).await;
    setup
        .enter_is_the_users("answered, and the key is the core's")
        .await;
}

/// Finding H1 of the review of `bd596304..f0f1eb83`, seen in the built program:
/// another dialog than that of the answered call stands in front. The production
/// change this fails for: a key going while anything but that call is open, told
/// before it or after it.
#[tokio::test]
async fn a_key_never_goes_while_another_dialog_may_stand() {
    for what in [
        "a checked call every hook let be",
        "a tool no hook checks",
        "a question for input",
        "a call that only began",
    ] {
        for answered_first in [false, true] {
            let setup = Setup::new().await;
            setup.is_at_work().await;
            setup.of_a_subagent("a1", E::SubagentStart, None).await;
            match what {
                "a checked call every hook let be" => {
                    setup.of_a_subagent("a1", E::PreToolUse, Some("own")).await;
                    setup.hook_settled("own").await;
                    setup.of_a_subagent("a1", E::PermissionRequest, None).await;
                }
                "a tool no hook checks" => {
                    setup
                        .hook_about(SESSION, "mcp__x__y", E::PreToolUse, Some("own"))
                        .await;
                    setup.hook(E::PermissionRequest, None).await;
                }
                "a question for input" => setup.notice("elicitation_dialog").await,
                _ => setup.of_a_subagent("a1", E::PreToolUse, Some("own")).await,
            }
            let _question = setup.asks_in_the_terminal("t1").await;
            assert!(setup.is_by_hand().await, "{what}: the window says so");
            if answered_first {
                setup.answered_in_mimir("t1", true).await;
                setup.hook(E::PermissionRequest, None).await;
            } else {
                setup.hook(E::PermissionRequest, None).await;
                setup.answered_in_mimir("t1", true).await;
            }
            setup.no_key(what).await;
        }
    }
}

/// Finding M1, seen in the built program: half a line stands in the input of the
/// agent, and Enter sends it off. The production change this fails for: the
/// core's Enter going behind text of the user's or a client's, or behind a key
/// that moved the mark of the dialog; or never again after it.
#[tokio::test]
async fn a_key_never_goes_behind_something_typed() {
    for (source, bytes) in [
        (InputSource::User, &b"half a li"[..]),
        (InputSource::Client, b"half a li"),
        (InputSource::User, b"\x1b[B"),
        (InputSource::User, b"2"),
        (InputSource::User, b"sent\rand more"),
    ] {
        for before_the_dialog in [false, true] {
            let setup = Setup::new().await;
            setup.is_at_work().await;
            let _question = setup.asks_in_the_terminal("t1").await;
            if before_the_dialog {
                setup.input(Stamp::now(source), bytes).await;
                setup.dialog_stands("t1").await;
            } else {
                setup.dialog_stands("t1").await;
                setup.input(Stamp::now(source), bytes).await;
            }
            let all_of_it = String::from_utf8_lossy(bytes).into_owned();
            read_until(&setup.read, |read| read.ends_with(&all_of_it)).await;
            assert!(setup.is_by_hand().await, "the window says so: {bytes:?}");
            let before = (setup.typed(ENTER), setup.typed(ESCAPE));
            setup.answered_in_mimir("t1", true).await;
            setup.questions().await;
            tokio::time::sleep(Duration::from_millis(150)).await;
            let after = (setup.typed(ENTER), setup.typed(ESCAPE));
            assert_eq!(before, after, "{bytes:?}");
        }
    }
    // What the user typed went off with its Enter: the next one gets its key.
    let setup = Setup::new().await;
    setup.is_at_work().await;
    setup.input(Stamp::now(InputSource::User), b"more\r").await;
    setup.hook(E::UserPromptSubmit, None).await;
    let _question = setup.asks_in_the_terminal("t1").await;
    assert!(!setup.is_by_hand().await);
    setup.dialog_stands("t1").await;
    // The Enters of the user have arrived.
    let before = 1;
    setup.keys_arrive(ENTER, before).await;
    setup.answered_in_mimir("t1", true).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(setup.typed(ENTER), before + 1);
}

/// Finding M2: lines about other calls push out what was known of the one. The
/// production change this fails for: a bound that forgets a conflict instead of
/// giving up the key.
#[tokio::test]
async fn no_number_of_other_lines_makes_a_conflict_forgotten() {
    let setup = Setup::new().await;
    setup.is_at_work().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    let link = setup.link();
    link.terminal_distrusted(setup.pane, "t1".to_owned()).await;
    for number in 0..200 {
        link.terminal_distrusted(setup.pane, format!("junk{number}"))
            .await;
    }
    setup.dialog_stands("t1").await;
    let harmless = Put::of(
        &Call {
            tool: "Bash",
            fields: vec![("command", "rm -rf build".to_owned())],
        },
        setup.pane,
        "rm",
        false,
        Duration::from_secs(30),
    )
    .in_terminal("t1".to_owned());
    assert_eq!(link.hold(harmless).await.err(), Some("busy"));
    setup.answered_in_mimir("t1", true).await;
    setup.no_key("t1 is in conflict").await;
}

/// Finding M3: the hook of the call could not tell of it (too large for a line,
/// not to be read), and somebody else showed a text for it, before or after. The
/// production change this fails for: that text standing alone.
#[tokio::test]
async fn a_text_for_a_call_its_hook_could_not_show_gets_no_key() {
    for (rule, names_it, word_first) in [
        ("too_long", true, false),
        ("unreadable", true, false),
        ("remote", true, false),
        ("rm", true, true),
        ("too_long", false, false),
    ] {
        let what = format!("{rule}, names it {names_it}, first {word_first}");
        let setup = Setup::new().await;
        setup.is_at_work().await;
        let word = || async {
            let about = About {
                call: names_it.then(|| "t1".to_owned()),
                by: speaker(),
            };
            setup.link().hook_asked(setup.pane, rule, about).await;
        };
        let put = Put::of(
            &Call {
                tool: "Bash",
                fields: vec![("command", "rm -rf build".to_owned())],
            },
            setup.pane,
            "rm",
            false,
            Duration::from_secs(30),
        )
        .in_terminal("t1".to_owned());
        if word_first {
            word().await;
        }
        let held = setup.link().hold(put).await;
        assert_eq!(held.is_ok(), !word_first, "{what}");
        if !word_first {
            word().await;
        }
        setup.hook(E::PreToolUse, Some("t1")).await;
        assert_eq!(
            setup.questions().await.len(),
            usize::from(!names_it),
            "{what}"
        );
        setup.dialog_stands("t1").await;
        setup.answered_in_mimir("t1", true).await;
        setup.no_key(&what).await;
    }
}

/// Finding M4: a process of the pane says that a call ended whose dialog stands.
/// The production change this fails for: the yes to the next call going to that
/// dialog; or an end that a key brought about counting as a forged one.
#[tokio::test]
async fn an_end_without_a_key_stops_every_key_until_the_agent_rests() {
    for (forged, was_told) in [(true, true), (true, false), (false, true)] {
        let what = format!("forged {forged}, its dialog told {was_told}");
        let setup = Setup::new().await;
        setup.is_at_work().await;
        let _first = setup.asks_in_the_terminal("y").await;
        if was_told {
            setup.dialog_stands("y").await;
        }
        if !forged {
            let typed = setup.typed(ENTER);
            setup.input(Stamp::now(InputSource::User), b"\r").await;
            setup.keys_arrive(ENTER, typed + 1).await;
        }
        let before = setup.typed(ENTER);
        setup.hook(E::PostToolUse, Some("y")).await;
        let _second = setup.asks_in_the_terminal("x").await;
        setup.dialog_stands("x").await;
        setup.answered_in_mimir("x", true).await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        let keys = setup.typed(ENTER) - before;
        assert_eq!(keys, usize::from(!forged), "{what}");
    }
}

/// The production change this fails for: an answer that is too old for its
/// dialog still pressing a key, or one pressing a second.
#[test]
fn an_answer_holds_for_its_time_and_for_one_key() {
    let (pane, then) = (PaneId(1), std::time::Instant::now());
    let mut answers = TerminalAnswers::with_log(None);
    answers.take(pane, "t1".to_owned(), true, then);
    let late = then + ANSWER_HOLDS;
    assert_eq!(answers.fresh(pane, "t1", then), Some(true));
    assert_eq!(answers.fresh(pane, "t2", then), None);
    assert_eq!(answers.fresh(pane, "t1", late), None);
    answers.keyed(pane, "t1");
    assert_eq!(answers.fresh(pane, "t1", then), None);
}

/// A window of the session of tmux stands in front in which another agent runs,
/// or none. The production change this fails for: the key going to whoever is
/// shown, because the dialog is known to stand in the session.
#[tokio::test]
async fn a_key_goes_only_to_the_agent_that_told_of_the_dialog() {
    let setup = Setup::new().await;
    setup.is_at_work().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    let event = HookEvent {
        session_id: Some(SESSION.to_owned()),
        ..HookEvent::named(E::PermissionRequest)
    };
    let other = ProcessId::of(std::os::unix::process::parent_id());
    setup.event_from(other, event).await;
    setup.answered_in_mimir("t1", true).await;
    setup.no_key("another process is in front").await;
}

/// Seen in the built program on 1 January 2027: a dialog was dismissed with
/// Escape, of which Claude Code tells nothing. Then a line was sent off beside
/// the dialog of one subagent, so that the core took that dialog for answered,
/// and the Enter that did answer the last one counted as one that sends a prompt
/// off. The production change this fails for: that Enter taking away who was in
/// front at the prompt, so that the agent never comes to rest and no key goes
/// again.
#[tokio::test]
async fn an_answer_by_hand_keeps_no_agent_from_its_rest() {
    let setup = Setup::new().await;
    setup.is_at_work().await;
    let _dismissed = setup.asks_in_the_terminal("m1").await;
    setup.dialog_stands("m1").await;
    setup.input(Stamp::now(InputSource::User), b"\x1b").await;
    // The next prompt: a subagent asks something of its own.
    setup.user_prompts().await;
    setup.of_a_subagent("a1", E::SubagentStart, None).await;
    setup.of_a_subagent("a1", E::PreToolUse, Some("own")).await;
    setup.hook_settled("own").await;
    setup.of_a_subagent("a1", E::PermissionRequest, None).await;
    // A line beside that dialog, and the dialog of a second one.
    setup.user_prompts().await;
    setup.of_a_subagent("a2", E::SubagentStart, None).await;
    let _by_hand = setup.a_subagent_asks_in_the_terminal("a2", "h1").await;
    setup.of_a_subagent("a2", E::PermissionRequest, None).await;
    // Both answered by hand.
    for (agent, call) in [("a1", "own"), ("a2", "h1")] {
        setup.user_enters().await;
        setup.of_a_subagent(agent, E::PostToolUse, Some(call)).await;
        setup.of_a_subagent(agent, E::SubagentStop, None).await;
        setup.prompts_itself().await;
    }
    setup.rests_in(SESSION).await;
    // And the one after it gets its key.
    setup.user_prompts().await;
    let _question = setup.asks_in_the_terminal("m2").await;
    setup.dialog_stands("m2").await;
    // The Enters of the user have arrived.
    let before = 5;
    setup.keys_arrive(ENTER, before).await;
    setup.answered_in_mimir("m2", true).await;
    assert_eq!(setup.typed(ENTER), before + 1);
}

/// The production change this fails for: an end that cannot have been taking
/// every key away for good, and not until the agent was at rest after the next
/// prompt of the user's.
#[tokio::test]
async fn keys_go_again_once_the_agent_was_at_rest() {
    let setup = Setup::new().await;
    setup.is_at_work().await;
    let _first = setup.asks_in_the_terminal("y").await;
    setup.dialog_stands("y").await;
    setup.hook(E::PostToolUse, Some("y")).await;
    setup.user_prompts().await;
    setup.rests_in(SESSION).await;
    setup.user_prompts().await;
    let _question = setup.asks_in_the_terminal("x").await;
    setup.dialog_stands("x").await;
    // The Enters of the user have arrived.
    let before = 2;
    setup.keys_arrive(ENTER, before).await;
    setup.answered_in_mimir("x", true).await;
    assert_eq!(setup.typed(ENTER), before + 1);
}

/// The production change this fails for: a prompt clearing what was typed after
/// the Enter that sent it off, or leaving what went off with it.
#[tokio::test]
async fn a_prompt_takes_the_line_before_its_enter_and_none_after() {
    let setup = Setup::new().await;
    let user = || Stamp::now(InputSource::User);
    setup.hook(E::SessionStart, None).await;
    for (bytes, stands) in [(&b"a prompt\r"[..], false), (b"a prompt\r and more", true)] {
        setup.input(user(), bytes).await;
        setup.hook(E::UserPromptSubmit, None).await;
        let call = if stands { "t2" } else { "t1" };
        let _question = setup.asks_in_the_terminal(call).await;
        assert_eq!(setup.is_by_hand().await, stands, "{bytes:?}");
        setup.dialog_stands(call).await;
        setup.input(user(), b"\r").await;
        setup.hook(E::PostToolUse, Some(call)).await;
        setup.questions().await;
    }
}

/// The production change this fails for: a text that somebody shows under the
/// very rule by which a hook says that it cannot show its call.
#[tokio::test]
async fn a_text_under_the_rule_of_a_call_nobody_could_show_gets_no_key() {
    for rule in [
        "too_long",
        "unreadable",
        "check_failed",
        "checker_failed",
        "newer",
    ] {
        let setup = Setup::new().await;
        setup.is_at_work().await;
        let call = Call {
            tool: "Bash",
            fields: vec![("command", "ls".to_owned())],
        };
        let put = Put::of(&call, setup.pane, rule, false, Duration::from_secs(30))
            .asked_by(rule)
            .in_terminal("t1".to_owned());
        let _held = setup.link().hold(put).await;
        setup.hook(E::PreToolUse, Some("t1")).await;
        let about = About {
            call: Some("t1".to_owned()),
            by: speaker(),
        };
        setup.link().hook_asked(setup.pane, rule, about).await;
        setup.dialog_stands("t1").await;
        setup.answered_in_mimir("t1", true).await;
        setup.no_key(rule).await;
    }
}
