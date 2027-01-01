//! What makes the core unsure whether a question of Mimir's hook stands in a
//! pane, and what ends that (`docs/SPEC.md`, "Der Agent fragt gerade selbst
//! etwas"; [`crate::core`], `question_doubt`): findings M1 to M3 of the review
//! of `43d38de9..c481c9e0`, and those of the two reviews before it.

use std::fs::rename;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;

use super::*;
use crate::audit::AuditLog;
use crate::data_place::DataPlace;
use crate::guard;
use crate::hook_server::{Checker, Found, Loss};

/// The session of an agent on a host whose lines name it.
const THERE: Option<&str> = Some("1f2e3d4c-5a43-4f0e-9d2a-6c1e8f3b2a12");

impl Setup {
    async fn came_back(&self) {
        let back = Envelope::CameBack(self.pane);
        assert!(self.core.envelopes.send(back).await.is_ok());
    }

    /// The user's prompt on a host, and about a minute after its answer the
    /// notice that the agent is idle: its `Stop` does not say what runs on.
    async fn user_has_an_answer_there(&self, session: Option<&str>) {
        self.user_enters().await;
        for name in [E::UserPromptSubmit, E::Stop] {
            self.remote_of(session, name, None, None).await;
        }
        assert!(self.is_the_users().await, "before the notice");
        self.idles_there(session).await;
    }

    async fn idles_there(&self, session: Option<&str>) {
        let event = HookEvent {
            session_id: session.map(str::to_owned),
            notification_type: Some("idle_prompt".to_owned()),
            ..HookEvent::named(E::Notification)
        };
        let told = Envelope::RemoteHookEvent {
            profile: HOST.to_owned(),
            pane: self.pane,
            mark: mark(),
            event: event.neutral(),
            at_ms: hook_server::now_ms(),
        };
        assert!(self.core.envelopes.send(told).await.is_ok());
    }

    /// The agent of this session is at rest.
    async fn rests_in(&self, session: &str) {
        let event = HookEvent {
            session_id: Some(session.to_owned()),
            reason: Some("at_rest".to_owned()),
            ..HookEvent::named(E::Stop)
        };
        self.event(event).await;
    }

    /// A subagent is done, and Claude Code sends itself a prompt.
    async fn prompts_itself(&self) {
        let event = HookEvent {
            session_id: Some(SESSION.to_owned()),
            reason: Some("self_made".to_owned()),
            ..HookEvent::named(E::UserPromptSubmit)
        };
        self.event(event).await;
    }

    /// Whether the last look lets something in for this program.
    async fn takes_a_write_for(&self, program: AgentProgram) -> bool {
        let write = super::super::Write {
            pane: self.pane,
            request: Request::Input {
                pane: self.pane,
                bytes: b"x".to_vec(),
            },
            stamp: Stamp::now(InputSource::Client),
            permit: TalkPermit::new(),
            program,
        };
        let (reply, answer) = oneshot::channel();
        let told = Envelope::TalkWrite(write, reply);
        assert!(self.core.envelopes.send(told).await.is_ok());
        answer.await.expect("an answer") == Response::Done
    }

    /// As after a start of Mimir: no hook was heard of this pane.
    async fn forget_what_was_heard(&self) {
        let forgets = Envelope::ForgetHeard(self.pane);
        assert!(self.core.envelopes.send(forgets).await.is_ok());
    }

    /// The notice of this kind, of the kept session.
    async fn notice(&self, kind: &str) {
        let notice = HookEvent {
            session_id: Some(SESSION.to_owned()),
            notification_type: Some(kind.to_owned()),
            ..HookEvent::named(E::Notification)
        };
        self.event(notice).await;
    }

    async fn of_a_subagent(&self, agent: &str, name: E, call: Option<&str>) {
        let event = HookEvent {
            session_id: Some(SESSION.to_owned()),
            tool_name: call.map(|_| "Bash".to_owned()),
            tool_use_id: call.map(str::to_owned),
            agent_id: Some(agent.to_owned()),
            ..HookEvent::named(name)
        };
        self.event(event).await;
    }

    pub(super) async fn event(&self, event: HookEvent) {
        let told = Envelope::HookEvent {
            pane: self.pane,
            mark: mark(),
            event: event.neutral(),
            at_ms: hook_server::now_ms(),
            sender: None,
        };
        assert!(self.core.envelopes.send(told).await.is_ok());
    }
}

/// Lets the second pass in which a loss may be followed by more of them.
async fn a_second() {
    tokio::time::sleep(Duration::from_millis(1_100)).await;
}

/// Seen with Claude Code 2.1.358: with a dialog open the agent ends its turn,
/// another subagent is done and Claude Code sends itself a prompt, and the
/// prompt of the user goes in as well. What does not come is a `Stop` that says
/// that nothing runs on. The production change this fails for: any of the
/// others ending a doubt; that one doing so without a prompt of the user's
/// before it, which a program in the pane cannot forge; or it ending none.
#[tokio::test]
async fn a_doubt_ends_with_the_agent_at_rest_after_the_users_prompt_and_with_nothing_else() {
    for came_back in [false, true] {
        let setup = Setup::new().await;
        setup.works().await;
        assert!(!setup.is_the_users().await);
        if came_back {
            setup.came_back().await;
        } else {
            setup.link().lost_local(None).await;
        }
        a_second().await;
        assert!(setup.is_the_users().await, "time alone ends nothing");
        setup.hook(E::Stop, None).await;
        assert!(setup.is_the_users().await, "the end of a turn");
        setup.notice("idle_prompt").await;
        assert!(setup.is_the_users().await, "the notice of an idle agent");
        setup.rests().await;
        assert!(setup.is_the_users().await, "a forged rest");
        setup.hook(E::UserPromptSubmit, None).await;
        setup.rests().await;
        assert!(setup.is_the_users().await, "a prompt nobody sent off");
        setup.hook(E::SessionStart, None).await;
        assert!(setup.is_the_users().await, "a session that begins");

        // What a client put in on its own, before such a prompt.
        let client = Stamp::now(InputSource::Client);
        setup.input(client, b"\x05\x15true\r").await;
        setup.hook(E::UserPromptSubmit, None).await;
        setup.rests().await;
        assert!(setup.is_the_users().await, "a command of a client");
        // Alt+Enter makes a new line and sends nothing off.
        setup
            .input(Stamp::now(InputSource::User), b"one\x1b\r")
            .await;
        setup.hook(E::UserPromptSubmit, None).await;
        setup.rests().await;
        assert!(setup.is_the_users().await, "a new line");
        // The user's own, with the prompt of another session behind it that
        // the agent started in its turn.
        setup.works().await;
        setup.user_enters().await;
        let other = "9c1d7e2f-5a43-4f0e-9d2a-6c1e8f3b2a11";
        setup.hook_of(other, E::UserPromptSubmit, None).await;
        setup.rests().await;
        assert!(setup.is_the_users().await, "of another session");
        // And with the one Claude Code says it made itself.
        setup.prompts_itself().await;
        setup.rests().await;
        assert!(setup.is_the_users().await, "a self-made prompt");

        setup.hook(E::UserPromptSubmit, None).await;
        setup.hook(E::Stop, None).await;
        assert!(setup.is_the_users().await, "a subagent runs on");
        setup.rests().await;
        assert!(!setup.is_the_users().await, "nothing runs on");
    }
}

/// A client's text goes in with the user's yes, and the agent takes it for a
/// prompt: that is the one yes a doubt costs. The production change this fails
/// for: the yes not counting, and Mimir asking for every text from then on.
#[tokio::test]
async fn the_users_yes_to_a_client_counts_as_their_enter() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.link().lost_local(None).await;
    a_second().await;
    setup.input(Stamp::agreed(), b"go on\r").await;
    assert!(setup.is_the_users().await, "the Enter alone is no evidence");
    setup.hook(E::UserPromptSubmit, None).await;
    setup.rests().await;
    assert!(!setup.is_the_users().await);
    // One Enter is one prompt.
    setup.link().lost_local(None).await;
    a_second().await;
    setup.hook(E::UserPromptSubmit, None).await;
    setup.rests().await;
    assert!(setup.is_the_users().await);
}

/// A settings file with these hooks of Mimir's.
fn settings(events: &[&str]) -> String {
    let entry = |event: &&str| {
        let command = match *event {
            "PreToolUse" => "/opt/mimir/mimir-hook check",
            _ => "/opt/mimir/mimir-hook",
        };
        format!(r#""{event}":[{{"hooks":[{{"type":"command","command":"{command}"}}]}}]"#)
    };
    let events: Vec<String> = events.iter().map(entry).collect();
    format!(r#"{{"hooks":{{{}}}}}"#, events.join(","))
}

/// Finding M1 of the review of `c481c9e0..9d07e04f`: two dialogs stand, Mimir
/// is started again, the user answers the first with Enter, and the next Enter
/// of a client is the yes to the second. That the core heard of no hook yet
/// says nothing right after a start: every pane is like that. The production
/// change this fails for: the Enter ending the doubt although a hook reports
/// here, or nobody can say; or a pane in which none does never getting out of
/// it (finding L1); or the Enter of a client counting there.
#[tokio::test]
async fn the_enter_alone_ends_a_doubt_only_where_the_settings_hold_no_reporting_hook() {
    let both = settings(&["PreToolUse", "UserPromptSubmit", "Stop"]);
    for (here, is_over) in [
        (Some(both.as_str()), false),
        (Some("no settings at all"), false),
        (None, false),
        (Some(settings(&["PreToolUse"]).as_str()), true),
        (Some("{}"), true),
    ] {
        for stamp in [Stamp::now(InputSource::User), Stamp::agreed()] {
            let setup = Setup::made(true, here).await;
            // It checks, which says nothing of whether it reports.
            setup.verdict(Verdict::NONE).await;
            setup.came_back().await;
            let client = Stamp::now(InputSource::Client);
            setup
                .input(client, b"\x05\x15tmux select-window -t 1\r")
                .await;
            assert!(setup.is_the_users().await, "{here:?}: a client's command");
            setup.input(stamp, b"\r").await;
            assert_eq!(setup.is_the_users().await, !is_over, "{here:?}");
        }
    }
    // Until one was heard all the same.
    let setup = Setup::with_settings("{}").await;
    setup.works().await;
    setup.came_back().await;
    setup.user_enters().await;
    assert!(setup.is_the_users().await);
    setup.user_has_an_answer().await;
    assert!(!setup.is_the_users().await);
}

/// Finding M4: a run that could not bind the socket of the hooks. They find
/// nobody there and ask by their own rules. The production change this fails
/// for: nothing being in doubt where nothing can be heard.
#[tokio::test]
async fn a_run_without_the_socket_of_the_hooks_leaves_every_enter_to_the_user() {
    let setup = Setup::with(false).await;
    setup.enter_is_the_users("nobody hears the hooks").await;
    setup.user_has_an_answer().await;
    assert_eq!(setup.front().await, InFront::Unknown, "and nobody will");
}

/// A doubt is about the hook of Claude Code. The production change this fails
/// for: another agent that is proven in front being held for ever, for no hook
/// will tell that it is at rest; or not at all, before the user looked; or the
/// Enter that lets it go ending the doubt about Claude Code, which may sit in
/// another window of the same session.
#[tokio::test]
async fn a_doubt_holds_another_agent_until_the_user_entered() {
    let others = [AgentProgram::OpenCode, AgentProgram::Codex];
    for on_a_host in [false, true] {
        let setup = Setup::new().await;
        if on_a_host {
            setup.on_host(host(true, None)).await;
        }
        setup.came_back().await;
        for program in AgentProgram::ALL {
            assert!(!setup.takes_a_write_for(program).await, "{program:?}");
        }
        setup.user_enters().await;
        assert!(!setup.takes_a_write_for(AgentProgram::ClaudeCode).await);
        for program in others {
            assert!(setup.takes_a_write_for(program).await, "{program:?}");
        }
        // What came since is another matter.
        tokio::time::sleep(Duration::from_millis(5)).await;
        setup.came_back().await;
        for program in others {
            assert!(!setup.takes_a_write_for(program).await, "{program:?}");
        }
    }
    // Nor does a hook of this machine that is heard by nobody hold one.
    let setup = Setup::with(false).await;
    assert!(!setup.takes_a_write_for(AgentProgram::ClaudeCode).await);
    assert!(setup.takes_a_write_for(AgentProgram::Codex).await);
    // And a question the core knows of holds everybody.
    setup.verdict(Verdict::ask("rm")).await;
    assert!(!setup.takes_a_write_for(AgentProgram::Codex).await);
    // So does an open call, here and on a host.
    for on_a_host in [false, true] {
        let setup = Setup::new().await;
        setup.works().await;
        setup.verdict(Verdict::NONE).await;
        if on_a_host {
            setup.on_host(host(true, None)).await;
            setup
                .remote_of(THERE, E::PreToolUse, Some("t1"), None)
                .await;
        } else {
            setup.hook(E::PreToolUse, Some("t1")).await;
        }
        setup.user_enters().await;
        assert!(!setup.takes_a_write_for(AgentProgram::Codex).await);
    }
}

/// Finding M2: two subagents, two dialogs, on a host whose lines name nothing;
/// the user answers the first, its subagent is done, and Claude Code sends
/// itself a prompt. With names the same, and after a start of Mimir. The
/// production change this fails for: that prompt being the user's word, or the
/// answer to one dialog counting for both.
#[tokio::test]
async fn the_answer_to_one_of_two_dialogs_leaves_the_other_to_the_user() {
    for with_names in [false, true] {
        for after_a_start in [false, true] {
            let what = format!("names {with_names}, after a start {after_a_start}");
            let name = |name: &'static str| with_names.then_some(name);
            let session = if with_names { THERE } else { None };
            let setup = Setup::new().await;
            setup.on_host(host(true, None)).await;
            setup
                .remote_of(session, E::UserPromptSubmit, None, None)
                .await;
            for (agent, call) in [("a1", "t1"), ("a2", "t2")] {
                for (event, call) in [
                    (E::SubagentStart, None),
                    (E::PreToolUse, name(call)),
                    (E::PermissionRequest, None),
                ] {
                    setup.remote_of(session, event, call, name(agent)).await;
                }
            }
            setup.remote_of(session, E::Stop, None, None).await;
            if after_a_start {
                setup.forget_what_was_heard().await;
                setup.came_back().await;
            }
            assert!(setup.is_the_users().await, "{what}: both stand");
            setup.user_enters().await;
            setup
                .remote_of(session, E::SubagentStop, None, name("a1"))
                .await;
            setup
                .remote_of(session, E::UserPromptSubmit, None, None)
                .await;
            setup.remote_of(session, E::Stop, None, None).await;
            assert!(setup.is_the_users().await, "{what}: one stands");
            // The user types a prompt beside it, which goes in.
            setup.user_enters().await;
            setup
                .remote_of(session, E::UserPromptSubmit, None, None)
                .await;
            setup.remote_of(session, E::Stop, None, None).await;
            assert!(setup.is_the_users().await, "{what}: it stands on");
            // Answered as well: by name both calls are over then. Without, or
            // where nobody knows what stood there, the agent has to say that
            // it is idle.
            setup.user_enters().await;
            setup
                .remote_of(session, E::SubagentStop, None, name("a2"))
                .await;
            let is_known = with_names && !after_a_start;
            assert_eq!(setup.is_the_users().await, !is_known, "{what}: answered");
            setup.user_enters().await;
            setup
                .remote_of(session, E::UserPromptSubmit, None, None)
                .await;
            setup.idles_there(session).await;
            assert!(!setup.is_the_users().await, "{what}: over");
        }
    }
}

/// Finding M3: a client writes `/clear` while a subagent asks, and a hook of
/// the user's holds the two events of the session up until the dialog stands.
/// Or a program in the pane says that a session ended, naming none. The
/// production change this fails for: a session that begins or ends taking the
/// question with it; or that question never ending.
#[tokio::test]
async fn a_session_that_begins_or_ends_leaves_the_question_to_the_user() {
    const NEXT: &str = "9c1d7e2f-5a43-4f0e-9d2a-6c1e8f3b2a11";
    for forged in [false, true] {
        let setup = Setup::new().await;
        setup.works().await;
        setup.of_a_subagent("a1", E::SubagentStart, None).await;
        setup.verdict(Verdict::ask("rm")).await;
        setup.of_a_subagent("a1", E::PreToolUse, Some("t1")).await;
        setup.of_a_subagent("a1", E::PermissionRequest, None).await;
        if forged {
            setup.event(HookEvent::named(E::SessionEnd)).await;
            assert!(setup.is_the_users().await, "forged");
            // Nor does the call of another one, named by nobody it kept.
            setup.hook_of(NEXT, E::Stop, None).await;
            assert!(setup.is_the_users().await, "forged, and a turn behind it");
            continue;
        }
        setup.hook(E::SessionEnd, None).await;
        assert!(setup.is_the_users().await, "ended");
        setup.hook_of(NEXT, E::SessionStart, None).await;
        assert!(setup.is_the_users().await, "began");
        setup.user_enters().await;
        setup.hook_of(NEXT, E::UserPromptSubmit, None).await;
        setup.hook_of(NEXT, E::Stop, None).await;
        assert!(setup.is_the_users().await, "the subagent runs on");
        setup.rests_in(NEXT).await;
        assert!(!setup.is_the_users().await);
    }
}

/// The same with the question in no call the core knows, and with a session
/// that nobody had named before: a program below the agent can send such a
/// line. The production change this fails for: an event being asked whether it
/// is the kept session's after it took its place.
#[tokio::test]
async fn a_session_nobody_knew_speaks_for_no_question() {
    let other = "9c1d7e2f-5a43-4f0e-9d2a-6c1e8f3b2a11";
    let setup = Setup::new().await;
    setup.hook(E::SessionStart, None).await;
    setup.hook_asked("rm").await;
    setup.hook_of(other, E::Stop, None).await;
    assert!(setup.is_the_users().await);
    setup.hook_of(other, E::SessionStart, None).await;
    assert!(!setup.asking().await);
    assert!(setup.is_the_users().await, "a doubt in its place");
}

/// The same for a question the core knows of. The production change this fails
/// for: the command of a client counting as the answer, or the prompt Claude
/// Code sends itself ending the mark while the dialog of a subagent stands.
#[tokio::test]
async fn a_known_question_outlives_what_the_agent_and_a_client_do() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.of_a_subagent("a1", E::SubagentStart, None).await;
    setup.of_a_subagent("a2", E::SubagentStart, None).await;
    setup.hook(E::Stop, None).await;
    setup.hook_asked("rm").await;
    assert!(setup.asking().await);
    setup.hook(E::UserPromptSubmit, None).await;
    assert!(setup.asking().await, "before its call was told");
    setup.of_a_subagent("a1", E::PreToolUse, Some("t1")).await;
    setup.hook(E::UserPromptSubmit, None).await;
    setup.hook(E::Stop, None).await;
    setup.notice("idle_prompt").await;
    assert!(setup.asking().await, "before its dialog was told");
    setup
        .of_a_subagent("a1", E::PermissionRequest, Some("t1"))
        .await;
    setup.of_a_subagent("a2", E::SubagentStop, None).await;
    setup.hook(E::UserPromptSubmit, None).await;
    setup.hook(E::Stop, None).await;
    setup.notice("idle_prompt").await;
    assert!(setup.asking().await, "while its dialog stands");
    let client = Stamp::now(InputSource::Client);
    setup
        .input(client, b"\x05\x15tmux select-window -t 1\r")
        .await;
    setup.hook(E::Stop, None).await;
    assert!(setup.asking().await, "a command of a client is no answer");
    setup.user_prompts().await;
    setup.hook(E::Stop, None).await;
    assert!(
        setup.is_the_users().await,
        "a line the user typed beside it"
    );
    setup.of_a_subagent("a1", E::PostToolUse, Some("t1")).await;
    setup.of_a_subagent("a1", E::SubagentStop, None).await;
    setup.hook(E::Stop, None).await;
    assert!(!setup.is_the_users().await, "the end of its call is");
}

/// A local call between its beginning and the last word of the hook, and the
/// hook ended after the core had said "none" (finding M3 a; "killed after
/// none"). The production change this fails for: the verdict of the core being
/// taken for the last word of the hook.
#[tokio::test]
async fn only_the_last_word_of_the_hook_makes_a_dialog_the_agents_own() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.verdict(Verdict::NONE).await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.enter_is_the_users("the hook has not said it").await;
    assert!(!setup.asking().await);
    setup.hook(E::PermissionRequest, Some("t1")).await;
    setup.enter_is_the_users("it never did").await;
    assert!(setup.asking().await);
    setup.hook(E::PostToolUse, Some("t1")).await;
    assert_eq!(setup.front().await, claude());

    setup.let_be("t2").await;
    assert_eq!(setup.front().await, claude(), "it runs, and may for long");
    // A second call beside it, whose hook is ended.
    setup.verdict(Verdict::NONE).await;
    setup.hook(E::PreToolUse, Some("t3")).await;
    setup.hook(E::PermissionRequest, Some("t3")).await;
    setup.enter_is_the_users("one of two").await;
}

/// Finding M1 of the review of `w-sec2`: the scripts on a host ask before
/// they connect where the working directory is no plain path, so the core
/// never hears of a check. The production change this fails for: the rule for
/// hosts wanting a verdict for the pane first, or asking the profile alone
/// while a checking hook stands in the settings of the host or nobody read
/// them.
#[tokio::test]
async fn on_a_host_every_dialog_is_the_users_without_a_check_before() {
    for (check, seen) in [
        (true, None),
        (true, Some(false)),
        (false, None),
        (false, Some(true)),
    ] {
        let setup = Setup::new().await;
        setup.on_host(host(check, seen)).await;
        setup.remote(E::UserPromptSubmit).await;
        assert!(!setup.is_the_users().await, "{check} {seen:?}: no dialog");
        // A verdict "none" of the core says nothing of what the script does.
        setup.verdict(Verdict::NONE).await;
        setup.remote(E::PreToolUse).await;
        setup.remote(E::PermissionRequest).await;
        assert!(setup.asking().await, "{check} {seen:?}: the dialog");
        assert!(setup.is_the_users().await, "{check} {seen:?}: the dialog");
        // The user refuses it, and has the agent do something else.
        setup.user_enters().await;
        setup.user_has_an_answer_there(None).await;
        assert!(!setup.is_the_users().await, "{check} {seen:?}: it is over");
    }
    // A host on which no hook of Mimir's checks.
    let setup = Setup::new().await;
    setup.on_host(host(false, Some(false))).await;
    setup.remote(E::PreToolUse).await;
    setup.remote(E::PermissionRequest).await;
    assert!(!setup.is_the_users().await, "no hook of Mimir's checks");
}

/// Finding M2. Claude Code shows its dialog while the hook that tells of it
/// still runs, another hook may take as long as it likes before that, and a
/// script on a host does not say that it asked. The production change this
/// fails for: the hold ending with time, with the end of another call or of
/// the turn, by an event of another session or one that names none; or lasting
/// beyond the end of its call.
#[tokio::test]
async fn a_call_that_began_on_a_host_holds_the_enter_until_it_is_over() {
    let setup = Setup::new().await;
    setup.on_host(host(true, None)).await;
    setup
        .remote_of(THERE, E::UserPromptSubmit, None, None)
        .await;
    setup
        .remote_of(THERE, E::PreToolUse, Some("t1"), None)
        .await;
    assert!(setup.is_the_users().await, "its dialog may stand");
    assert!(!setup.asking().await, "and nobody told of one");
    // No script of a host says that it asks nothing; whoever does is not it.
    setup.hook_settled("t1").await;
    assert!(setup.is_the_users().await, "a word nobody there can say");
    let other = Some("9c1d7e2f-5a43-4f0e-9d2a-6c1e8f3b2a11");
    for (session, name, call) in [
        (THERE, E::PostToolUse, Some("t0")),
        (THERE, E::PostToolUse, None),
        (THERE, E::Stop, None),
        (THERE, E::UserPromptSubmit, None),
        (None, E::PostToolUse, Some("t1")),
        (other, E::PostToolUse, Some("t1")),
        (other, E::UserPromptSubmit, None),
        (other, E::Stop, None),
    ] {
        setup.remote_of(session, name, call, None).await;
        assert!(setup.is_the_users().await, "{session:?} {name:?} {call:?}");
    }
    setup
        .remote_of(THERE, E::PostToolUse, Some("t1"), None)
        .await;
    assert!(!setup.is_the_users().await, "it is over");

    // A subagent's, which outlives the prompt of the user and ends with it.
    setup
        .remote_of(THERE, E::PreToolUse, Some("t2"), Some("a1"))
        .await;
    setup.user_enters().await;
    setup
        .remote_of(THERE, E::UserPromptSubmit, None, None)
        .await;
    assert!(setup.is_the_users().await, "its dialog may be to come");
    setup
        .remote_of(THERE, E::SubagentStop, None, Some("a1"))
        .await;
    assert!(!setup.is_the_users().await, "the subagent is over");

    // Once its dialog was told and the user pressed Enter, it may run or stand.
    setup
        .remote_of(THERE, E::PreToolUse, Some("t3"), None)
        .await;
    setup
        .remote_of(THERE, E::PermissionRequest, None, None)
        .await;
    assert!(setup.asking().await);
    setup.user_enters().await;
    assert!(setup.is_the_users().await, "answered, or typed beside it");
    setup
        .remote_of(THERE, E::PostToolUse, Some("t3"), None)
        .await;
    assert!(!setup.is_the_users().await, "over");

    let setup = Setup::new().await;
    setup.on_host(host(false, Some(false))).await;
    setup.remote(E::PreToolUse).await;
    assert!(!setup.is_the_users().await, "no hook of Mimir's checks");
}

/// A host whose lines name nothing: an end there may be that of any call. The
/// production change this fails for: the calls being counted, or the user
/// never getting out of it.
#[tokio::test]
async fn without_ids_a_call_holds_until_the_agent_is_at_rest() {
    let setup = Setup::new().await;
    setup.on_host(host(true, None)).await;
    setup.remote(E::UserPromptSubmit).await;
    setup.remote(E::PreToolUse).await;
    setup.remote(E::PostToolUse).await;
    setup.remote(E::Stop).await;
    setup.remote(E::UserPromptSubmit).await;
    setup.idles_there(None).await;
    assert!(setup.is_the_users().await);
    setup.user_has_an_answer_there(None).await;
    assert!(!setup.is_the_users().await);

    // Nor do the counts end the mark of a question, once a prompt came while
    // something ran: they say too little from then on.
    setup.remote(E::SubagentStart).await;
    setup.verdict(Verdict::ask("rm")).await;
    setup.remote(E::PreToolUse).await;
    setup.remote(E::UserPromptSubmit).await;
    setup.remote(E::Stop).await;
    assert!(setup.asking().await);
}

/// The same finding, after a start of Mimir: the pane came back to a session
/// of tmux, and what stood there is known to nobody. The production change
/// this fails for: nothing being in doubt then, or the doubt holding on after
/// the next prompt of the user.
#[tokio::test]
async fn a_pane_that_came_back_on_a_host_is_in_doubt_until_the_agent_is_at_rest() {
    let setup = Setup::new().await;
    setup.on_host(host(true, None)).await;
    setup.came_back().await;
    assert!(setup.is_the_users().await);
    setup.remote_of(THERE, E::Stop, None, None).await;
    setup
        .remote_of(THERE, E::UserPromptSubmit, None, None)
        .await;
    assert!(setup.is_the_users().await, "no prompt of the user's");
    setup.user_has_an_answer_there(THERE).await;
    assert!(!setup.is_the_users().await);

    // Where no hook of Mimir's checks there is nothing to doubt.
    let setup = Setup::new().await;
    setup.on_host(host(false, Some(false))).await;
    setup.came_back().await;
    assert!(!setup.is_the_users().await);
}

/// Finding L2: a checking hook stands on the host, and the profile has it
/// report nothing: whatever it asks, nobody tells the core. The production
/// change this fails for: such a host passing for one without hooks.
#[tokio::test]
async fn a_host_whose_checking_hook_is_never_heard_leaves_every_enter_to_the_user() {
    for (seen, is_the_users) in [(Some(true), true), (Some(false), false), (None, false)] {
        let there = host(false, seen);
        there.switch_hooks(false);
        let setup = Setup::new().await;
        setup.on_host(there).await;
        assert_eq!(setup.is_the_users().await, is_the_users, "{seen:?}");
        setup.user_enters().await;
        setup.remote(E::UserPromptSubmit).await;
        setup.idles_there(None).await;
        assert_eq!(setup.is_the_users().await, is_the_users, "{seen:?}");
    }
}

/// Finding M2 of the review of `w-sec2`, on a host: the core hears that lines
/// were lost. The production change this fails for: a lost line leaving the
/// Enter to a client; the doubt ending right after the loss, while more may
/// be lost untold; or never ending.
#[tokio::test]
async fn lost_lines_of_a_host_put_its_panes_in_doubt() {
    for of_a_pane in [true, false] {
        let setup = Setup::new().await;
        setup.on_host(host(false, Some(false))).await;
        setup.remote(E::UserPromptSubmit).await;
        assert!(!setup.is_the_users().await);
        let pane = of_a_pane.then_some(setup.pane);
        setup.link().lost_remote("another", pane, 1).await;
        assert!(!setup.is_the_users().await, "of another host");
        setup.link().lost_remote(HOST, pane, 1).await;
        assert!(setup.is_the_users().await);
        setup.user_enters().await;
        setup.remote(E::UserPromptSubmit).await;
        setup.idles_there(None).await;
        assert!(setup.is_the_users().await, "right after the loss");
        a_second().await;
        assert!(setup.is_the_users().await, "time alone ends nothing");
        setup.remote(E::Stop).await;
        assert!(setup.is_the_users().await, "nor does the end of the turn");
        setup.user_has_an_answer_there(None).await;
        assert!(!setup.is_the_users().await);
    }
}

/// Finding M2 on this machine, over the real socket: a program holds every
/// place, and all three ways by which the core hears of a question are shut.
/// The production change this fails for: a connection that is turned away
/// without a word to the core.
#[tokio::test]
async fn a_full_hook_socket_here_leaves_no_enter_to_a_client() {
    // This agent reports nothing, and its settings say so.
    let setup = Setup::with_settings("{}").await;
    assert_eq!(setup.front().await, claude());
    let socket = setup._place.path().join("private/hook.sock");
    let mut held = Vec::new();
    for _ in 0..=hook_server::MAX_CONNECTIONS {
        held.push(std::os::unix::net::UnixStream::connect(&socket).expect("a connection"));
    }
    for _ in 0..500 {
        if setup.front().await != claude() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    setup.enter_is_the_users("the socket is full").await;
    drop(held);

    // So no event ends it: the Enter that the pane took, which had the
    // user's yes, does.
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    setup.enter_is_the_users("time alone ends nothing").await;
    let enter = Request::Input {
        pane: setup.pane,
        bytes: b"\r".to_vec(),
    };
    assert_eq!(setup.core.request(enter).await, Response::Done);
    for _ in 0..500 {
        if setup.front().await == claude() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the doubt never ended");
}

/// The way from the line of the hook to the mark, and the log: one entry for
/// a question that is news to the core, none beside the entry of the check
/// (finding L8 of the review of `w-sec2`). The production change this fails
/// for: the line reaching no pane, or two entries for one question.
#[tokio::test]
async fn the_line_of_the_hook_sets_the_mark_and_is_logged_once() {
    let setup = Setup::new().await;
    let place = setup._place.path().join("audit");
    let log = Arc::new(AuditLog::open(&place).expect("a log"));
    let checker = Checker::of(&DataPlace::of_embedded(None));
    let entries = || {
        let text = std::fs::read_to_string(place.join("audit.log")).unwrap_or_default();
        text.lines()
            .filter(|line| line.contains("too_long"))
            .count()
    };
    let line = guard::asked_line("0123456789abcdef0123456789abcdef", "too_long");
    let line = line.strip_suffix(b"\n").expect("a line");
    for round in 0..2 {
        let pane = setup.pane;
        let found = |_| async move { Found::Pane(pane) };
        let answer =
            hook_server::answer_check(line, found, &checker, None, &log, &setup.link()).await;
        let answer = answer.expect("an answer");
        assert_eq!(answer.verdict, Some(Verdict::ask("too_long")));
        assert_eq!(answer.lost, None);
        setup.enter_is_the_users("the line came").await;
        assert_eq!(entries(), 1, "round {round}");
    }
}

/// Finding M3, over the real socket: what was accepted and said nothing, what
/// nobody can read, a word of the hook whose sender is in no pane, and a log
/// that cannot be written. The production change this fails for: one of them
/// being dropped without a word to the core; or a line of somebody who is
/// known to be in no pane of this Mimir counting as lost.
#[tokio::test]
async fn a_line_that_does_not_reach_the_core_puts_the_panes_here_in_doubt() {
    const ELSEWHERE: &str = "fedcba9876543210fedcba9876543210";
    let asked = guard::asked_line(ELSEWHERE, "rm");
    let settled = guard::settled_line(ELSEWHERE, "t1");
    let event = format!(
        r#"{{"v":1,"mark":"{ELSEWHERE}","event":{{"hook_event_name":"Stop","session_id":"{SESSION}"}}}}"#
    );
    let of_nobody = format!("{event}\n").into_bytes();
    for (what, line, is_lost) in [
        ("nothing", Vec::new(), true),
        ("no end", b"{\"v\":1".to_vec(), true),
        ("no message", b"rubbish\n".to_vec(), true),
        ("asked, by somebody outside", asked, true),
        ("an event from outside", of_nobody, false),
        ("a word from outside", settled, false),
    ] {
        let setup = Setup::with(true).await;
        assert_eq!(setup.front().await, claude());
        setup.say(line).await;
        assert_eq!(setup.is_the_users().await, is_lost, "{what}");
    }
}

impl Setup {
    fn socket(&self) -> PathBuf {
        self._place.path().join("private/hook.sock")
    }

    /// Says this to the socket of the hooks, and waits until the other end is
    /// done with it.
    async fn say(&self, line: Vec<u8>) {
        let socket = self.socket();
        let said = tokio::task::spawn_blocking(move || {
            let mut stream = UnixStream::connect(socket).expect("a connection");
            stream.write_all(&line).expect("the line goes out");
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let _ = stream.read_to_end(&mut Vec::new());
        });
        said.await.expect("said");
    }
}

/// Not a test of its own: the program of a pane starts this test binary with
/// it alone, to send the event of a hook from inside that pane.
#[test]
fn a_hook_in_a_pane() {
    let variable = |name| std::env::var(name).ok();
    if variable("MIMIR_TEST_SENDS").is_none() {
        return;
    }
    let (socket, mark) = (variable("MIMIR_HOOK_SOCKET"), variable("MIMIR_PANE_MARK"));
    let mut stream = UnixStream::connect(socket.expect("a socket")).expect("a connection");
    let event = format!(r#"{{"hook_event_name":"UserPromptSubmit","session_id":"{SESSION}"}}"#);
    let mark = mark.expect("a mark");
    writeln!(stream, r#"{{"v":1,"mark":"{mark}","event":{event}}}"#).expect("the line goes out");
    let _ = stream.read_to_end(&mut Vec::new());
}

/// Finding M3 b: the log refuses the entry, so the event of a pane is dropped,
/// and that pane is in doubt, and no other. The production change this fails
/// for: the event being dropped and nobody knowing.
#[tokio::test]
async fn a_line_whose_entry_cannot_be_written_leaves_its_pane_in_doubt() {
    for is_written in [true, false] {
        let setup = Setup::with(true).await;
        let place = setup._place.path();
        if !is_written {
            // A directory in the place of the file: nobody can write there.
            let log = place.join("audit/hooks/audit.log");
            let _ = std::fs::remove_file(&log);
            std::fs::create_dir(&log).expect("in its place");
        }
        let done = place.join("done");
        let test = std::env::current_exe().expect("this test");
        let script = format!(
            "MIMIR_TEST_SENDS=1 '{}' --exact \
             core::talk_to::tests::question_doubt::a_hook_in_a_pane; : >'{}'; exec cat",
            test.display(),
            done.display()
        );
        let opened = setup.core.request(Request::OpenPane {
            command: Some(vec!["/bin/sh".into(), "-c".into(), script]),
            directory: None,
            session: None,
            columns: 80,
            rows: 24,
        });
        let Response::PaneOpened { pane } = opened.await else {
            panic!("no pane");
        };
        for _ in 0..3000 {
            if done.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(done.exists(), "the hook is done");
        let (reply, answer) = oneshot::channel();
        let asked = Envelope::IsTheUsers(pane, reply);
        assert!(setup.core.envelopes.send(asked).await.is_ok());
        let (is_the_users, _) = answer.await.expect("an answer");
        assert_eq!(is_the_users, !is_written, "written: {is_written}");
        assert!(!setup.is_the_users().await, "the pane beside it");
    }
}

/// What a line means that did not come to its pane. The production change this
/// fails for: one that is nobody's counting as lost (every call of an agent in
/// a session no pane shows would leave all panes in doubt), or one of which
/// that is not known passing for one.
#[test]
fn only_a_line_that_is_known_to_be_nobodys_is_no_loss() {
    let pane = PaneId(7);
    assert_eq!(
        Found::Pane(pane).loss_if_dropped(true),
        Some(Loss::Of(pane))
    );
    assert_eq!(Found::Pane(pane).loss_if_dropped(false), None);
    assert_eq!(Found::Nobody.loss_if_dropped(true), None);
    assert_eq!(Found::Unknown.loss(), Some(Loss::OfAny));
    assert_eq!(Found::NotProven(pane).loss(), Some(Loss::Of(pane)));
}

/// Finding M3 d: a program of the user moves the socket of the hooks away, and
/// every hook asks by itself and can tell nobody. The production change this
/// fails for: the core not looking, before the proof and before the write; or
/// the doubt going with the socket coming back.
#[tokio::test]
async fn a_hook_socket_that_was_moved_away_leaves_no_enter_to_a_client() {
    let setup = Setup::with(true).await;
    setup.works().await;
    assert_eq!(setup.front().await, claude());
    let aside = setup.socket().with_extension("aside");
    rename(setup.socket(), &aside).expect("moved");
    assert_eq!(setup.front().await, InFront::Unknown, "before the proof");
    rename(&aside, setup.socket()).expect("moved back");
    a_second().await;
    setup.user_has_an_answer().await;
    assert_eq!(setup.front().await, InFront::Unknown, "it was away since");
    a_second().await;
    setup.user_has_an_answer().await;
    assert_eq!(setup.front().await, claude());
    let answer = setup
        .talk_while(async { rename(setup.socket(), &aside).expect("moved") })
        .await;
    let is_refused = matches!(answer, Response::Error { .. });
    assert!(is_refused, "moved away meanwhile: {answer:?}");
    assert_eq!(setup.front().await, InFront::Unknown, "it is away");
    rename(&aside, setup.socket()).expect("moved back");
    a_second().await;
    assert_eq!(setup.front().await, InFront::Unknown, "it was away");
    setup.hook(E::Stop, None).await;
    assert_eq!(
        setup.front().await,
        InFront::Unknown,
        "only the agent at rest after a prompt ends it"
    );
    a_second().await;
    setup.user_has_an_answer().await;
    assert_eq!(setup.front().await, claude());
}

/// Seen by hand after a start of Mimir: the window asks for a pane that is not
/// isolated by the name of its session alone, and the core took it for a new
/// one. The production change this fails for: a session of this machine that
/// was there before its pane leaving the Enter to a client; or every new pane
/// being in doubt.
#[tokio::test]
async fn a_pane_here_that_came_back_to_its_session_is_in_doubt_and_a_new_one_is_not() {
    if mimir_testkit::programs::need("tmux").is_none() {
        return;
    }
    let place = tempfile::tempdir().expect("a place");
    let socket = place.path().join("tmux.socket");
    let _tmux = mimir_testkit::tmux::Guard::at(&socket);
    for (run, came_back) in [("first", false), ("second", true)] {
        let private = place.path().join(run);
        std::fs::create_dir(&private).expect("a directory");
        std::fs::set_permissions(&private, Permissions::from_mode(0o700)).expect("closed");
        let hooks = HookListener::bind(&private.join("hook.sock"), &private.join("audit"));
        let (core, _events) = Core::start(CoreOptions {
            hooks: Some(hooks.expect("a socket")),
            shell: "/bin/sh".into(),
            tmux: TmuxServer {
                socket: TmuxSocket::Path(socket.clone()),
                ..TmuxServer::default()
            },
            ..CoreOptions::default()
        });
        let opened = core.request(Request::OpenPane {
            command: Some(vec!["/bin/sleep".into(), "300".into()]),
            directory: None,
            session: Some("one".into()),
            columns: 80,
            rows: 24,
        });
        let Response::PaneOpened { pane } = opened.await else {
            panic!("no pane");
        };
        let (reply, answer) = oneshot::channel();
        let asked = Envelope::IsTheUsers(pane, reply);
        assert!(core.envelopes.send(asked).await.is_ok());
        assert_eq!(
            answer.await.expect("an answer"),
            (came_back, false),
            "{run}"
        );
        core.stop().await;
    }
}
