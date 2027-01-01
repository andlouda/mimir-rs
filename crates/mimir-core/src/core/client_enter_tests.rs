//! The one exception to "only the user answers a question of Mimir's hook
//! in a terminal" (`super::super::client_enter`; `docs/SPEC.md`, "Wer am
//! Socket antwortet", point 4): one Enter of an AI client from another pane,
//! for calls the core knows and judged, with its entries in the log first.
//! Every condition on its own, and each one failing closed: the Enter stays
//! the user's, as before there was the exception.
//!
//! Written without having been run (`W-ASK-NOTES.txt`).

use mimir_proto::HeldOutcome;

use super::*;
use crate::core::client_enter::YES_WORD;

/// A pane the client runs in: another one than the pane of the tests.
const ELSEWHERE: PaneId = PaneId(4242);

impl Setup {
    /// The core is told of a call its hook does not hold, as it judged it.
    async fn noted(&self, call: &str, only_user: bool) {
        let link = self.link();
        link.note_asked(self.pane, call.to_owned(), only_user).await;
    }

    /// The hook of the pane holds nothing and has Claude Code ask about this
    /// call in the terminal: the core is told of the call, the call begins,
    /// and the hook says that it asks.
    async fn asks_in_the_terminal(&self, call: &str, only_user: bool) {
        self.noted(call, only_user).await;
        self.hook(E::PreToolUse, Some(call)).await;
        self.hook_asked("rm").await;
    }

    /// What the core says to a client in this pane that wants to answer the
    /// question with an Enter.
    async fn admit(&self, client_pane: Option<PaneId>, bind: bool) -> HeldOutcome {
        let asked = Request::AdmitEnter {
            pane: self.pane,
            client_pane,
            bind,
        };
        match self.core.request(asked).await {
            Response::HeldAnswered { outcome } => outcome,
            other => panic!("no answer about the Enter: {other:?}"),
        }
    }

    /// How many entries of a client's yes stand in the log of the hooks.
    fn logged_yes(&self) -> usize {
        let Ok(files) = std::fs::read_dir(self._place.path().join("audit")) else {
            return 0;
        };
        files
            .flatten()
            .map(|file| read(&file.path()).matches(YES_WORD).count())
            .sum()
    }

    /// An Enter alone of a client for the agent.
    async fn client_enters(&self) -> Response {
        self.core
            .talk_to(self.pane, None, true, TalkPermit::new())
            .await
    }

    /// The core binds no Enter, writes nothing, and the Enter stays the
    /// user's.
    async fn stays_the_users(&self, why: &str) {
        let said = self.admit(Some(ELSEWHERE), true).await;
        assert_ne!(said, HeldOutcome::Answered, "{why}");
        assert_eq!(self.logged_yes(), 0, "{why}");
        self.enter_is_the_users(why).await;
    }
}

/// The production change this fails for: the Enter going without the core's
/// entry in the log, on a look that binds nothing, more than once for one
/// yes, or not at all where everything holds.
#[tokio::test]
async fn one_enter_goes_once_the_yes_is_in_the_log() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.asks_in_the_terminal("t1", false).await;
    setup.enter_is_the_users("nobody said yes").await;

    // Asked about, nothing is written and nothing goes.
    let asked = setup.admit(Some(ELSEWHERE), false).await;
    assert_eq!(asked, HeldOutcome::Answered);
    assert_eq!(setup.logged_yes(), 0);
    setup.enter_is_the_users("only asked about").await;

    // Bound: the entry first, then the agent is named and one Enter goes.
    let bound = setup.admit(Some(ELSEWHERE), true).await;
    assert_eq!(bound, HeldOutcome::Answered);
    assert_eq!(setup.logged_yes(), 1);
    // Bound again while the yes holds: no second entry.
    assert_eq!(
        setup.admit(Some(ELSEWHERE), true).await,
        HeldOutcome::Answered
    );
    assert_eq!(setup.logged_yes(), 1);
    assert_eq!(setup.front().await, claude());
    assert_eq!(setup.client_enters().await, Response::Done);
    read_until(&setup.read, |read| read.contains('\r')).await;

    // One yes, one Enter.
    assert_eq!(setup.front().await, InFront::Unknown, "the yes is used");
    let second = setup.client_enters().await;
    assert!(matches!(second, Response::Error { .. }), "{second:?}");
    assert_eq!(read(&setup.read).matches('\r').count(), 1);
}

/// The production change this fails for: the core admitting an Enter for a
/// question it does not know to stand, for a call nobody told it of, for
/// one that is kept for the user, or for one that has no id.
#[tokio::test]
async fn every_call_the_question_may_be_about_has_to_be_known_and_a_clients() {
    // No question of the hook is known to stand.
    let setup = Setup::new().await;
    setup.works().await;
    setup.noted("t1", false).await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    assert_eq!(
        setup.admit(Some(ELSEWHERE), true).await,
        HeldOutcome::Gone
    );
    assert_eq!(setup.logged_yes(), 0);

    // The hook asks, and nobody told the core of the call.
    let setup = Setup::new().await;
    setup.works().await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook_asked("rm").await;
    setup.stays_the_users("a call nobody noted").await;
    // Told of another one.
    setup.noted("t0", false).await;
    setup.stays_the_users("another call was noted").await;

    // The call is kept for the user.
    let setup = Setup::new().await;
    setup.works().await;
    setup.asks_in_the_terminal("t1", true).await;
    setup.stays_the_users("kept for the user").await;
    // A second word on it cannot make it a client's.
    setup.noted("t1", false).await;
    setup.stays_the_users("once kept, kept").await;

    // A call without an id is open beside it: nobody can say what it is.
    let setup = Setup::new().await;
    setup.works().await;
    setup.asks_in_the_terminal("t1", false).await;
    setup.hook(E::PreToolUse, None).await;
    setup.stays_the_users("a call without an id").await;
}

/// The production change this fails for: of two questions that wait in one
/// terminal, the one a client may answer letting an Enter through while the
/// other is kept for the user, or is unknown: the Enter answers whichever
/// dialog stands in front.
#[tokio::test]
async fn two_questions_of_which_one_is_the_users_let_no_enter_through() {
    // One of the two is kept for the user.
    let setup = Setup::new().await;
    setup.works().await;
    setup.asks_in_the_terminal("t1", false).await;
    setup.asks_in_the_terminal("t2", true).await;
    setup.stays_the_users("one of two is kept").await;

    // One of the two is unknown to the core.
    let setup = Setup::new().await;
    setup.works().await;
    setup.asks_in_the_terminal("t1", false).await;
    setup.hook(E::PreToolUse, Some("t2")).await;
    setup.stays_the_users("one of two is unknown").await;

    // Both are a client's: one yes covers both, with an entry for each.
    let setup = Setup::new().await;
    setup.works().await;
    setup.asks_in_the_terminal("t1", false).await;
    setup.asks_in_the_terminal("t2", false).await;
    let bound = setup.admit(Some(ELSEWHERE), true).await;
    assert_eq!(bound, HeldOutcome::Answered);
    assert_eq!(setup.logged_yes(), 2);
}

/// The production change this fails for: an Enter admitted for a client
/// nobody placed or one in the pane of the call, for an isolated pane, for a
/// pane in doubt, or where the core hears no hooks.
#[tokio::test]
async fn who_asks_and_what_the_core_knows_of_the_pane_count() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.asks_in_the_terminal("t1", false).await;
    // Whoever cannot be placed may be the agent itself.
    assert_eq!(
        setup.admit(None, true).await,
        HeldOutcome::ClientNotPlaced
    );
    assert_eq!(
        setup.admit(Some(setup.pane), true).await,
        HeldOutcome::OwnCall
    );
    assert_eq!(setup.logged_yes(), 0);
    setup.enter_is_the_users("nobody who may asked").await;

    // A line of a hook was lost: what stands there is in doubt.
    let lost = Envelope::LocalHooksLost(Some(setup.pane));
    assert!(setup.core.envelopes.send(lost).await.is_ok());
    setup.stays_the_users("the pane is in doubt").await;

    // The pane is isolated.
    let setup = Setup::new().await;
    setup.works().await;
    setup.asks_in_the_terminal("t1", false).await;
    let isolated = Request::KeepIsolation {
        pane: setup.pane,
        isolated: true,
    };
    assert_eq!(setup.core.request(isolated).await, Response::Done);
    assert_eq!(
        setup.admit(Some(ELSEWHERE), true).await,
        HeldOutcome::PaneClosed
    );
    assert_eq!(setup.logged_yes(), 0);

    // The core hears no hooks: nothing it was told can be trusted to be all.
    let setup = Setup::with(false).await;
    setup.works().await;
    setup.asks_in_the_terminal("t1", false).await;
    let said = setup.admit(Some(ELSEWHERE), true).await;
    assert_ne!(said, HeldOutcome::Answered);
    setup.enter_is_the_users("nobody hears the hooks").await;
}

/// The production change this fails for: a yes that is in the log letting
/// an Enter through after the calls changed (another call began, or the
/// hook said a second word on one), or letting text through.
#[tokio::test]
async fn a_yes_is_for_the_very_calls_and_for_an_enter_alone() {
    // Another call began since the yes.
    let setup = Setup::new().await;
    setup.works().await;
    setup.asks_in_the_terminal("t1", false).await;
    assert_eq!(
        setup.admit(Some(ELSEWHERE), true).await,
        HeldOutcome::Answered
    );
    setup.hook(E::PreToolUse, Some("t2")).await;
    setup.enter_is_the_users("another call began").await;

    // The hook said a second word on the call: its yes is over.
    let setup = Setup::new().await;
    setup.works().await;
    setup.asks_in_the_terminal("t1", false).await;
    assert_eq!(
        setup.admit(Some(ELSEWHERE), true).await,
        HeldOutcome::Answered
    );
    setup.noted("t1", false).await;
    setup.enter_is_the_users("a second word on the call").await;

    // Text is no Enter: nothing of it goes, and the yes is not used by it.
    let setup = Setup::new().await;
    setup.works().await;
    setup.asks_in_the_terminal("t1", false).await;
    assert_eq!(
        setup.admit(Some(ELSEWHERE), true).await,
        HeldOutcome::Answered
    );
    let text = Some("hello".to_owned());
    let said = setup
        .core
        .talk_to(setup.pane, text, true, TalkPermit::new())
        .await;
    assert!(matches!(said, Response::Error { .. }), "{said:?}");
    let went = read(&setup.read);
    assert!(!went.contains("hello") && !went.contains('\r'), "{went:?}");
    assert_eq!(setup.client_enters().await, Response::Done);
    read_until(&setup.read, |read| read.contains('\r')).await;
}
