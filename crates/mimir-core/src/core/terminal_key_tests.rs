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
use crate::core::terminal_key::KEY_WORD;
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
        let read = read.replace("\u{1b}[200~", "").replace(PASTE_ENDS, "");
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
    setup.works().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    setup.dialog_stands("t1").await;
    setup.no_key("nobody answered").await;
    setup.answered_in_mimir("t1", true).await;
    read_until(&setup.read, |read| read.contains(ENTER)).await;
    // One answer, one key: a second word on the same call presses nothing.
    setup.answered_in_mimir("t1", true).await;
    setup.answered_in_mimir("t1", false).await;
    assert_eq!(setup.typed(ENTER), 1);
    assert_eq!(setup.typed(ESCAPE), 0);
    assert_eq!(setup.keys_logged(), 1);

    let setup = Setup::new().await;
    setup.works().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    setup.dialog_stands("t1").await;
    setup.answered_in_mimir("t1", false).await;
    read_until(&setup.read, |read| read.ends_with(ESCAPE)).await;
    assert_eq!(setup.typed(ESCAPE), 1);
    assert_eq!(setup.typed(ENTER), 0);
}

/// The production change this fails for: a key pressed before the agent
/// told that its dialog stands (it would go into its input line), or an
/// answer that came first never getting its key.
#[tokio::test]
async fn the_key_waits_for_the_dialog() {
    let setup = Setup::new().await;
    setup.works().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    setup.answered_in_mimir("t1", true).await;
    setup.no_key("no dialog was told").await;
    setup.dialog_stands("t1").await;
    read_until(&setup.read, |read| read.contains(ENTER)).await;
    assert_eq!(setup.typed(ENTER), 1);
}

/// The production change this fails for: of two dialogs that wait in one
/// terminal, a key being pressed while nobody can say which is in front,
/// although both were answered; or none once only one is left.
#[tokio::test]
async fn two_waiting_dialogs_get_no_key_until_one_is_left() {
    let setup = Setup::new().await;
    setup.works().await;
    let _first = setup.asks_in_the_terminal("t1").await;
    let _second = setup.asks_in_the_terminal("t2").await;
    setup.dialog_stands("t1").await;
    setup.answered_in_mimir("t1", true).await;
    setup.no_key("one of two answered").await;
    setup.answered_in_mimir("t2", false).await;
    setup.no_key("both answered, the order unknown").await;
    // The first is answered by hand, and the dialog of the second is told.
    setup.hook(E::PostToolUse, Some("t1")).await;
    setup.dialog_stands("t2").await;
    read_until(&setup.read, |read| read.ends_with(ESCAPE)).await;
    assert_eq!(setup.typed(ESCAPE), 1);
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
    setup.works().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    setup.dialog_stands("t1").await;
    setup.answered_in_mimir("t0", true).await;
    setup.no_key("an answer to another call").await;

    // Another call is open beside it that nobody answered.
    let setup = Setup::new().await;
    setup.works().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    setup.hook(E::PreToolUse, Some("t2")).await;
    setup.dialog_stands("t1").await;
    setup.answered_in_mimir("t1", true).await;
    setup.no_key("a second call nobody answered").await;

    // A call without an id is open beside it.
    let setup = Setup::new().await;
    setup.works().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    setup.hook(E::PreToolUse, None).await;
    setup.dialog_stands("t1").await;
    setup.answered_in_mimir("t1", true).await;
    setup.no_key("a call without an id").await;

    // A line of a hook was lost: what stands there is in doubt.
    let setup = Setup::new().await;
    setup.works().await;
    let _question = setup.asks_in_the_terminal("t1").await;
    setup.dialog_stands("t1").await;
    let lost = Envelope::LocalHooksLost(Some(setup.pane));
    assert!(setup.core.envelopes.send(lost).await.is_ok());
    setup.answered_in_mimir("t1", true).await;
    setup.no_key("the pane is in doubt").await;

    // The core hears no hooks.
    let setup = Setup::with(false).await;
    setup.works().await;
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
    setup.works().await;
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
    setup.works().await;
    let mut first = setup.asks_in_the_terminal("t1").await;
    assert_eq!(setup.link().hold(other(&setup)).await.err(), Some("busy"));
    assert!(setup.questions().await.is_empty(), "neither is shown");
    assert_eq!(
        first.answer.try_recv(),
        Ok(Ended::Without(Unanswered::ByHand))
    );
    setup.dialog_stands("t1").await;
    setup.answered_in_mimir("t1", true).await;
    setup.no_key("two hooks, two texts").await;

    // The second word comes after the first was answered, before its key.
    let setup = Setup::new().await;
    setup.works().await;
    let _first = setup.asks_in_the_terminal("t1").await;
    setup.answered_in_mimir("t1", true).await;
    assert_eq!(setup.link().hold(other(&setup)).await.err(), Some("busy"));
    setup.dialog_stands("t1").await;
    setup.no_key("answered, then another text").await;

    // A word that was not read at all counts against the call as well.
    let setup = Setup::new().await;
    setup.works().await;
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
