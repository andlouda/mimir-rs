//! A held call of an isolated pane (`docs/SPEC.md`, "Mimir fragt im eigenen
//! Fenster: halten statt fragen"; the owner's decision of 1 January 2027,
//! finding M1 of the review of `w-ask`: "Du wirst gefragt, KI nie"): the
//! question stands for the user, and no AI client answers it. Through a
//! real core, with the panes of `talk_to_tests.rs`.
//!
//! Written without having been run (`W-ASK-NOTES.txt`).

use mimir_proto::{HeldCall, HeldOutcome};

use super::*;
use crate::core::held_calls::{Ended, Put, Waiting, Who};
use crate::guard::Call;

/// A pane a client runs in: another one than the pane of the tests.
const ELSEWHERE: PaneId = PaneId(4242);

impl Setup {
    async fn isolate(&self, isolated: bool) {
        let asked = Request::KeepIsolation {
            pane: self.pane,
            isolated,
        };
        assert_eq!(self.core.request(asked).await, Response::Done);
    }

    /// The hook of the pane has `rm -rf build` held, as a question a client
    /// may answer.
    async fn holds_a_call(&self) -> Result<Waiting, &'static str> {
        let call = Call {
            tool: "Bash",
            fields: vec![("command", "rm -rf build".to_owned())],
        };
        let put = Put::of(&call, self.pane, "rm", false, Duration::from_secs(30));
        self.link().hold(put).await
    }

    async fn held(&self) -> Vec<HeldCall> {
        match self.core.request(Request::HeldCalls {}).await {
            Response::HeldCalls { calls } => calls,
            other => panic!("no list of held calls: {other:?}"),
        }
    }

    /// The answer of an AI client that runs in another pane.
    async fn client_answers(&self, question: u64, yes: bool) -> HeldOutcome {
        let asked = Request::AnswerHeld {
            question,
            yes,
            by_client: true,
            named_pane: Some(self.pane),
            client_pane: Some(ELSEWHERE),
        };
        match self.core.request(asked).await {
            Response::HeldAnswered { outcome } => outcome,
            other => panic!("no answer: {other:?}"),
        }
    }
}

/// The production change this fails for: a call of an isolated pane being
/// refused without a question, its question being one a client may answer
/// (with a yes or with a no), or the user's yes not counting there.
#[tokio::test]
async fn the_question_of_an_isolated_pane_stands_for_the_user_alone() {
    let setup = Setup::new().await;
    setup.isolate(true).await;
    let waiting = setup.holds_a_call().await.expect("held, and not refused");
    let Waiting {
        question,
        answer,
        written,
    } = waiting;
    let told = setup.held().await;
    assert_eq!(told.len(), 1);
    assert!(told[0].only_user, "no client says yes for an isolated pane");

    // No AI client answers it, with a yes or with a no; it stands on.
    for yes in [true, false] {
        let said = setup.client_answers(question, yes).await;
        assert_eq!(said, HeldOutcome::PaneClosed, "{yes}");
    }
    assert_eq!(setup.held().await.len(), 1);

    // The user does. The hook server writes the entry and says so.
    let asked = Request::AnswerHeld {
        question,
        yes: true,
        by_client: false,
        named_pane: None,
        client_pane: None,
    };
    let hook_server = async {
        let ended = answer.await;
        let _ = written.send(true);
        ended
    };
    let (said, ended) = tokio::join!(setup.core.request(asked), hook_server);
    assert_eq!(
        said,
        Response::HeldAnswered {
            outcome: HeldOutcome::Answered
        }
    );
    assert_eq!(ended, Ok(Ended::Yes(Who::User)));
}

/// The production change this fails for: a question ending with a no when
/// its pane is isolated, a client still answering it from then on, or the
/// question becoming a client's again when the isolation is lifted.
#[tokio::test]
async fn a_question_stays_when_its_pane_is_isolated_and_is_the_users_from_then_on() {
    let setup = Setup::new().await;
    let mut waiting = setup.holds_a_call().await.expect("held");
    assert!(!setup.held().await[0].only_user);

    setup.isolate(true).await;
    assert!(waiting.answer.try_recv().is_err(), "it was not ended");
    let told = setup.held().await;
    assert_eq!(told.len(), 1);
    assert!(told[0].only_user);
    let said = setup.client_answers(waiting.question, true).await;
    assert_eq!(said, HeldOutcome::PaneClosed);

    // Lifted again: what was kept for the user stays kept.
    setup.isolate(false).await;
    assert!(setup.held().await[0].only_user);
    let said = setup.client_answers(waiting.question, true).await;
    assert_eq!(said, HeldOutcome::OnlyUser);
    assert!(waiting.answer.try_recv().is_err());
}
