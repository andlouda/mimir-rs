//! What stops text and Enter for an agent on their way, and whose question
//! only the user answers (`docs/SPEC.md`, "Text und Enter an einen
//! Agenten"; findings M3 and "Enter while the agent asks" of the review of
//! `w-open`). The panes run real programs; only who sits at their terminal
//! is made up, as an SSH host says it: then a fixed time passes between the
//! text and its Enter.

use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use mimir_agents::claude::{HookEvent, HookEventName as E};
use mimir_proto::ssh::{HostAgents, SshProfile};
use mimir_proto::{
    AgentEvidence, AgentInFront, AgentProgram, ErrorCode, Event, HookSenderKind, HostHooksChange,
    InFront, PaneId, Request, Response,
};
use tokio::sync::{mpsc, oneshot};

use crate::core::{Core, CoreLink, CoreOptions, Envelope, TmuxServer, TmuxSocket};
use crate::guard::Verdict;
use crate::hook_server::{self, HookListener};
use crate::host::{
    Answer, Capabilities, Host, HostError, LocalHost, PaneHooks, Session, SessionSpec,
};
use crate::input_latch::{InputSource, Stamp};
use crate::pane_mark::PaneMark;
use crate::record::RecordSite;
use crate::remote_hooks::{plan_checked, Checking, HookSender, HostFile, HostSettings};
use crate::ssh::{SshClient, SshHost};
use crate::talk_permit::TalkPermit;

const PASTE_ENDS: &str = "\u{1b}[201~";

/// This machine, which says of every pane that Claude Code is in front.
struct WithAnAgent {
    machine: LocalHost,
}

fn claude() -> InFront {
    InFront::Agent(AgentInFront {
        program: AgentProgram::ClaudeCode,
        process: 50,
        started: 7,
        evidence: AgentEvidence::HostSays,
        path: None,
    })
}

impl Host for WithAnAgent {
    fn name(&self) -> String {
        "with an agent".to_owned()
    }

    fn capabilities(&self) -> Answer<'_, Capabilities> {
        self.machine.capabilities()
    }

    fn open(&self, spec: SessionSpec) -> Result<Session, HostError> {
        self.machine.open(spec)
    }

    fn open_with_hooks(&self, spec: SessionSpec, hooks: &PaneHooks) -> Result<Session, HostError> {
        self.machine.open_with_hooks(spec, hooks)
    }

    fn sessions(&self) -> Answer<'_, Vec<String>> {
        Box::pin(async { Vec::new() })
    }

    fn end_session<'a>(&'a self, name: &'a str) -> Answer<'a, Result<(), HostError>> {
        self.machine.end_session(name)
    }

    fn agent_in_front(&self, _process: u32) -> Answer<'_, Result<InFront, HostError>> {
        Box::pin(async { Ok(claude()) })
    }
}

/// A core with a pane whose program takes pasted text and writes down all it
/// reads.
struct Setup {
    core: Core,
    pane: PaneId,
    read: PathBuf,
    _events: mpsc::Receiver<Event>,
    _place: tempfile::TempDir,
}

fn read(at: &Path) -> String {
    String::from_utf8_lossy(&std::fs::read(at).unwrap_or_default()).into_owned()
}

/// Waits until the program has read something that ends the wait.
async fn read_until(at: &Path, is_enough: impl Fn(&str) -> bool) {
    for _ in 0..1000 {
        if is_enough(&read(at)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the program read only {:?}", read(at));
}

impl Setup {
    async fn new() -> Self {
        Self::with(true).await
    }

    /// `hooks`: with the socket of the hooks ([`Setup::socket`]). Which hooks
    /// are set up on this machine nobody can say.
    async fn with(hooks: bool) -> Self {
        Self::made(hooks, None).await
    }

    /// With a home whose settings file of Claude Code says this.
    async fn with_settings(settings: &str) -> Self {
        Self::made(true, Some(settings)).await
    }

    async fn made(hooks: bool, settings: Option<&str>) -> Self {
        let place = tempfile::tempdir().expect("a place");
        let home = settings.map(|settings| {
            let home = place.path().join("home");
            std::fs::create_dir_all(home.join(".claude")).expect("a home");
            std::fs::write(home.join(".claude/settings.json"), settings).expect("settings");
            home
        });
        let machine = LocalHost::new(
            "/bin/sh".into(),
            TmuxServer {
                program: "/nonexistent/mimir-test-tmux".into(),
                socket: TmuxSocket::Path(place.path().join("tmux")),
            },
            Vec::new(),
        );
        let bound = hooks.then(|| {
            let private = place.path().join("private");
            std::fs::create_dir(&private).expect("a directory");
            std::fs::set_permissions(&private, Permissions::from_mode(0o700)).expect("closed");
            let audit = place.path().join("audit");
            HookListener::bind(&private.join("hook.sock"), &audit).expect("a socket")
        });
        let options = CoreOptions {
            hooks: bound,
            home,
            shell: "/bin/sh".into(),
            ..CoreOptions::default()
        };
        let (core, events) = Core::start_on(options, std::sync::Arc::new(WithAnAgent { machine }));
        let read = place.path().join("read");
        let script = format!(
            r"stty raw -echo; printf '\033[?2004h'; exec cat > {}",
            read.display()
        );
        let opened = core
            .request(Request::OpenPane {
                command: Some(vec!["/bin/sh".into(), "-c".into(), script]),
                directory: None,
                session: None,
                columns: 80,
                rows: 24,
            })
            .await;
        let Response::PaneOpened { pane } = opened else {
            panic!("no pane: {opened:?}");
        };
        let setup = Self {
            core,
            pane,
            read,
            _events: events,
            _place: place,
        };
        setup.takes_pasted_text().await;
        setup
    }

    /// Waits until the pane has seen its program ask for the marks.
    async fn takes_pasted_text(&self) {
        for _ in 0..500 {
            let paste = Request::PasteAsText {
                pane: self.pane,
                text: "first".to_owned(),
            };
            if self.core.request(paste).await == Response::Done {
                read_until(&self.read, |read| read.ends_with(PASTE_ENDS)).await;
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the program never asked for the marks");
    }

    async fn front(&self) -> InFront {
        let asked = Request::AgentInFront { pane: self.pane };
        match self.core.request(asked).await {
            Response::AgentInFront { front } => front,
            other => panic!("no answer about the agent: {other:?}"),
        }
    }

    /// The checking hook says that it asks nothing about this call.
    async fn hook_settled(&self, call: &str) {
        self.link().hook_settled(self.pane, call.to_owned()).await;
    }

    /// A call the hook let be began.
    async fn let_be(&self, call: &str) {
        self.verdict(Verdict::NONE).await;
        self.hook(E::PreToolUse, Some(call)).await;
        self.hook_settled(call).await;
    }

    /// The user presses Enter in the pane. Back once the core knows that the
    /// pane took it.
    async fn user_enters(&self) {
        self.input(Stamp::now(InputSource::User), b"\r").await;
    }

    async fn input(&self, stamp: Stamp, bytes: &[u8]) {
        let (reply, answer) = oneshot::channel();
        let input = Request::Input {
            pane: self.pane,
            bytes: bytes.to_vec(),
        };
        let told = Envelope::Request(input, stamp, reply);
        assert!(self.core.envelopes.send(told).await.is_ok());
        assert_eq!(answer.await.expect("an answer"), Response::Done);
        // The word that the pane took it comes back to the core behind it.
        tokio::time::sleep(Duration::from_millis(60)).await;
    }

    /// The turn of the agent is over, and nothing of it runs on.
    async fn rests(&self) {
        let event = HookEvent {
            session_id: Some(SESSION.to_owned()),
            reason: Some("at_rest".to_owned()),
            ..HookEvent::named(E::Stop)
        };
        self.event(event).await;
    }

    /// The user's prompt, and the agent is done with it: the one thing that
    /// ends a doubt.
    async fn user_has_an_answer(&self) {
        self.user_prompts().await;
        self.rests().await;
    }

    /// The user's prompt: their Enter, and the event of Claude Code.
    async fn user_prompts(&self) {
        self.user_enters().await;
        self.hook(E::UserPromptSubmit, None).await;
    }

    async fn verdict(&self, verdict: Verdict) {
        let told = Envelope::Checked {
            site: RecordSite::Local,
            pane: self.pane,
            verdict,
            mode: None,
            at_ms: 1,
        };
        assert!(self.core.envelopes.send(told).await.is_ok());
    }

    /// The checking hook says that its last word on a call is a question.
    async fn hook_asked(&self, rule: &'static str) {
        self.link().hook_asked(self.pane, rule).await;
    }

    fn link(&self) -> CoreLink {
        CoreLink(self.core.envelopes.downgrade())
    }

    /// An event of a hook of the agent, about this call if one is named.
    async fn hook(&self, name: E, call: Option<&str>) {
        self.hook_of("0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10", name, call)
            .await;
    }

    async fn hook_of(&self, session: &str, name: E, call: Option<&str>) {
        self.hook_about(session, "Bash", name, call).await;
    }

    /// The same about a call of this tool.
    async fn hook_about(&self, session: &str, tool: &str, name: E, call: Option<&str>) {
        let event = HookEvent {
            name,
            session_id: Some(session.to_owned()),
            transcript_path: None,
            tool_name: call.map(|_| tool.to_owned()),
            tool_use_id: call.map(str::to_owned),
            agent_id: None,
            notification_type: None,
            source: None,
            reason: None,
        };
        let told = Envelope::HookEvent {
            pane: self.pane,
            mark: PaneMark::parse("0123456789abcdef0123456789abcdef").expect("a mark"),
            event: event.neutral(),
            at_ms: 1,
            sender: None,
        };
        assert!(self.core.envelopes.send(told).await.is_ok());
    }

    /// The agent has a prompt of the user's to work on.
    async fn works(&self) {
        self.hook(E::SessionStart, None).await;
        self.hook(E::UserPromptSubmit, None).await;
    }

    /// Hands over a text with its Enter, and lets something happen once the
    /// program has read the text: before the Enter.
    async fn talk_while(&self, happens: impl std::future::Future<Output = ()>) -> Response {
        self.talk_with(&TalkPermit::new(), happens).await
    }

    async fn talk_with(
        &self,
        permit: &TalkPermit,
        happens: impl std::future::Future<Output = ()>,
    ) -> Response {
        let text = Some("hello".to_owned());
        let call = self.core.talk_to(self.pane, text, true, permit.clone());
        let (answer, ()) = tokio::join!(call, async {
            read_until(&self.read, |read| {
                read.contains("hello") && read.ends_with(PASTE_ENDS)
            })
            .await;
            happens.await;
        });
        answer
    }

    /// The call was stopped, and what the program got is the text alone.
    fn has_no_enter(&self, answer: &Response, what: &str) {
        let is_refused = matches!(
            answer,
            Response::Error { code: ErrorCode::Unavailable, message }
                if message.contains("Enter was not sent")
        );
        assert!(is_refused, "{what}: {answer:?}");
        let read = read(&self.read);
        assert!(
            read.contains("hello") && !read.contains('\r'),
            "{what}: {read:?}"
        );
    }
}

/// Without this the tests below could pass because no Enter ever goes in.
#[tokio::test]
async fn text_and_enter_reach_the_agent_where_nobody_says_no() {
    let setup = Setup::new().await;
    let answer = setup.talk_while(async {}).await;
    assert_eq!(answer, Response::Done);
    read_until(&setup.read, |read| read.ends_with('\r')).await;
}

/// Finding M3 of the review of `w-open`: the user closes the pane, and
/// seconds later the Enter of a client goes in all the same. The production
/// change this fails for: the isolation being looked at when the call begins
/// and not when it writes.
#[tokio::test]
async fn closing_the_pane_stops_the_enter_that_is_on_its_way() {
    let setup = Setup::new().await;
    let answer = setup
        .talk_while(async {
            let isolated = Request::KeepIsolation {
                pane: setup.pane,
                isolated: true,
            };
            assert_eq!(setup.core.request(isolated).await, Response::Done);
        })
        .await;
    setup.has_no_enter(&answer, "isolated");
    // And nothing begins there.
    let answer = setup
        .core
        .talk_to(setup.pane, None, true, TalkPermit::new())
        .await;
    assert!(matches!(answer, Response::Error { .. }), "{answer:?}");
    assert_eq!(setup.front().await, InFront::Unknown);
    assert!(!read(&setup.read).contains('\r'));
}

/// The same for "off", "all off" and a locked vault, which the gate says by
/// ending the permit. The production change this fails for: the call living
/// on what let it in when it began.
#[tokio::test]
async fn a_permit_that_ended_stops_the_enter_and_lets_nothing_begin() {
    let setup = Setup::new().await;
    let permit = TalkPermit::new();
    let answer = setup.talk_with(&permit, async { permit.end() }).await;
    setup.has_no_enter(&answer, "the permit ended");
    let before = read(&setup.read);
    let answer = setup
        .core
        .talk_to(setup.pane, Some("again".to_owned()), true, permit)
        .await;
    assert!(
        matches!(&answer, Response::Error { message, .. } if message.contains("nothing was sent")),
        "{answer:?}"
    );
    assert_eq!(read(&setup.read), before);
}

/// The last look, right where the core writes: whatever came in between the
/// proof and this write is found there. The production change this fails for:
/// one of its looks taken out, which the proof before it would cover
/// in every other test.
#[tokio::test]
async fn the_last_look_holds_a_write_back_by_itself() {
    for what in [
        "nothing",
        "the permit",
        "isolated",
        "the hook asks",
        "lines were lost",
        "the socket is away",
    ] {
        let setup = Setup::with(true).await;
        setup.works().await;
        let permit = TalkPermit::new();
        match what {
            "the permit" => permit.end(),
            "isolated" => {
                let isolated = Request::KeepIsolation {
                    pane: setup.pane,
                    isolated: true,
                };
                assert_eq!(setup.core.request(isolated).await, Response::Done);
            }
            "the hook asks" => setup.verdict(Verdict::ask("rm")).await,
            "lines were lost" => setup.link().lost_local(None).await,
            "the socket is away" => {
                let socket = setup._place.path().join("private/hook.sock");
                std::fs::remove_file(socket).expect("the socket is taken away");
            }
            _ => {}
        }
        let write = super::Write {
            pane: setup.pane,
            request: Request::Input {
                pane: setup.pane,
                bytes: b"\r".to_vec(),
            },
            stamp: Stamp::now(InputSource::Client),
            permit,
            program: AgentProgram::ClaudeCode,
        };
        let (reply, answer) = tokio::sync::oneshot::channel();
        let told = Envelope::TalkWrite(write, reply);
        assert!(setup.core.envelopes.send(told).await.is_ok());
        let answer = answer.await.expect("an answer");
        if what == "nothing" {
            assert_eq!(answer, Response::Done);
            read_until(&setup.read, |read| read.ends_with('\r')).await;
        } else {
            assert!(super::says(&answer, super::HELD_BACK), "{what}: {answer:?}");
            assert!(!read(&setup.read).contains('\r'), "{what}");
        }
    }
}

/// The agent asks because of Mimir's hook while the text is on its way. The
/// production change this fails for: the Enter being the yes to `rm`.
#[tokio::test]
async fn a_question_of_mimirs_hook_stops_the_enter_that_is_on_its_way() {
    let setup = Setup::new().await;
    setup.works().await;
    let answer = setup
        .talk_while(async { setup.verdict(Verdict::ask("rm")).await })
        .await;
    setup.has_no_enter(&answer, "the hook asked");
}

/// The owner's word: "dann soll das auf jeden fall gemacht werden". The
/// production change this fails for: a dialog of the agent's own ("may I
/// edit this file?") holding text and Enter up.
#[tokio::test]
async fn what_the_agent_asks_of_its_own_holds_nothing_up() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.let_be("t1").await;
    setup.hook(E::PermissionRequest, Some("t1")).await;
    assert_eq!(setup.front().await, claude());
    let answer = setup
        .core
        .talk_to(setup.pane, None, true, TalkPermit::new());
    assert_eq!(answer.await, Response::Done);
    read_until(&setup.read, |read| read.ends_with('\r')).await;
}

/// The production change this fails for: the question of Mimir's hook being
/// known only once its dialog was told, or never being over.
#[tokio::test]
async fn a_question_of_mimirs_hook_is_the_users_from_the_verdict_until_its_call_ended() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.verdict(Verdict::ask("rm")).await;
    assert_eq!(setup.front().await, InFront::Unknown, "before the dialog");
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook(E::PermissionRequest, Some("t1")).await;
    assert_eq!(setup.front().await, InFront::Unknown, "the dialog");
    let enter = setup
        .core
        .talk_to(setup.pane, None, true, TalkPermit::new())
        .await;
    assert!(matches!(enter, Response::Error { .. }), "{enter:?}");
    assert!(!read(&setup.read).contains('\r'));
    setup.hook(E::PostToolUse, Some("t1")).await;
    assert_eq!(setup.front().await, claude(), "it is over");
}

/// The review: "a parallel call that is judged harmless would wipe the mark
/// of the `rm` beside it". The production change this fails for: a verdict on
/// another call, its end, or an agent this one started ending the question.
#[tokio::test]
async fn a_call_beside_it_does_not_end_the_question_of_mimirs_hook() {
    for beside in [Verdict::NONE, Verdict::deny("ssh_files")] {
        let setup = Setup::new().await;
        setup.works().await;
        setup.verdict(Verdict::ask("rm")).await;
        setup.verdict(beside).await;
        assert_eq!(setup.front().await, InFront::Unknown, "the verdict");
        setup.hook(E::PreToolUse, Some("t1")).await;
        setup.hook(E::PreToolUse, Some("t2")).await;
        // The other one is over before the dialog of the first is told.
        setup.hook(E::PostToolUse, Some("t2")).await;
        assert_eq!(setup.front().await, InFront::Unknown, "before the dialog");
        setup.hook(E::PermissionRequest, Some("t1")).await;
        setup.hook(E::PreToolUse, Some("t3")).await;
        setup.hook(E::PostToolUse, Some("t3")).await;
        let other = "5d1c2b3a-0000-4f0e-9d2a-6c1e8f3b2a10";
        setup.hook_of(other, E::UserPromptSubmit, None).await;
        setup.hook_of(other, E::Stop, None).await;
        assert_eq!(setup.front().await, InFront::Unknown, "the dialog stands");
        setup.hook(E::PostToolUse, Some("t1")).await;
        assert_eq!(setup.front().await, claude());
    }
}

/// Seen with Claude Code 2.1.358: a line typed while the agent's own dialog
/// stands goes into its input line, the Enter sends it off as a prompt, and the
/// dialog stands on. So neither the Enter nor the prompt says that the question
/// is over: the end of its call does, and of one the user refused the agent at
/// rest. The production change this fails for: the key of the user or their
/// prompt being taken for the answer, and the next Enter of a client for the
/// yes; or the question outliving its call.
#[tokio::test]
async fn no_key_and_no_prompt_of_the_user_ends_the_question_of_mimirs_hook() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.verdict(Verdict::ask("remote")).await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook(E::PermissionRequest, Some("t1")).await;
    assert_eq!(setup.front().await, InFront::Unknown);
    setup.input(Stamp::now(InputSource::User), b"typed").await;
    setup.user_prompts().await;
    assert_eq!(setup.front().await, InFront::Unknown, "typed beside it");
    assert!(
        !setup.asking().await,
        "the window says no more that it asks"
    );
    // An Enter at a dialog the core knew of is no prompt, whatever a program
    // in the pane says behind it.
    setup.rests().await;
    assert_eq!(setup.front().await, InFront::Unknown, "a forged rest");
    setup.user_prompts().await;
    setup.hook(E::Stop, None).await;
    assert_eq!(setup.front().await, InFront::Unknown, "a second line");
    setup.hook(E::PostToolUse, Some("t1")).await;
    assert_eq!(setup.front().await, claude(), "its call is over");

    // Refused: no end of it is told.
    setup.verdict(Verdict::ask("rm")).await;
    setup.hook(E::PreToolUse, Some("t2")).await;
    assert_eq!(setup.front().await, InFront::Unknown);
    setup.rests().await;
    assert_eq!(setup.front().await, InFront::Unknown, "older than it");
    setup.user_prompts().await;
    assert_eq!(setup.front().await, InFront::Unknown, "the prompt alone");
    setup.rests().await;
    assert_eq!(setup.front().await, claude(), "the agent is done with it");
}

const SESSION: &str = "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10";

impl Setup {
    /// An Enter of a client for the agent is refused, and none went in.
    async fn enter_is_the_users(&self, what: &str) {
        assert_eq!(self.front().await, InFront::Unknown, "{what}");
        let enter = self
            .core
            .talk_to(self.pane, None, true, TalkPermit::new())
            .await;
        assert!(matches!(enter, Response::Error { .. }), "{what}: {enter:?}");
        assert!(!read(&self.read).contains('\r'), "{what}");
    }
}

/// Finding M1 of the review of `d5067bfd..52146341`: the hook asked where
/// the core's own verdict was "none" or the core never heard of the call (a
/// working directory that is none, a call too long, a core that was late,
/// another Mimir's pattern, the hook's own path), and the Enter of a client
/// was the yes. The production change this fails for: the core going by its
/// own verdict alone, or a "none" for that call or one beside it wiping what
/// the hook said last.
#[tokio::test]
async fn what_the_hook_says_it_asked_is_the_users_whatever_the_core_judged() {
    for cores_own in [None, Some(Verdict::NONE)] {
        let setup = Setup::new().await;
        setup.works().await;
        if let Some(verdict) = cores_own {
            setup.verdict(verdict).await;
        }
        setup.hook_asked("unreadable").await;
        setup.enter_is_the_users("before the dialog").await;
        setup.verdict(Verdict::NONE).await;
        setup.hook(E::PreToolUse, Some("t1")).await;
        setup.hook(E::PermissionRequest, Some("t1")).await;
        setup.enter_is_the_users("the dialog").await;
        setup.hook(E::PostToolUse, Some("t1")).await;
        assert_eq!(setup.front().await, claude(), "it is over");
    }
}

/// The same where even that word did not come: the hook died, was ended or
/// never reached the core, and the shell around it asked. The production
/// change this fails for: a dialog about a checked tool being taken for the
/// agent's own where Mimir's hook checks and no verdict stands for the call;
/// a verdict for a call that is over long ago counting for it; or a "none"
/// being used for two dialogs.
#[tokio::test]
async fn a_dialog_the_core_heard_no_verdict_for_is_the_users_where_the_hook_checks() {
    let setup = Setup::new().await;
    setup.works().await;
    // A call that was let be, and is over: Mimir's hook checks here.
    setup.verdict(Verdict::NONE).await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook(E::PostToolUse, Some("t1")).await;
    assert_eq!(setup.front().await, claude());
    // The next one asks, and nobody told the core of a verdict.
    setup.hook(E::PreToolUse, Some("t2")).await;
    setup.hook(E::PermissionRequest, Some("t2")).await;
    setup.enter_is_the_users("no verdict").await;
    setup.hook(E::PostToolUse, Some("t2")).await;
    assert_eq!(setup.front().await, claude(), "it is over");

    // One word of the hook is one dialog of the agent's own, not two.
    setup.let_be("t3").await;
    setup.hook(E::PermissionRequest, Some("t3")).await;
    assert_eq!(setup.front().await, claude(), "the agent's own");
    setup.hook(E::PreToolUse, Some("t4")).await;
    setup.hook(E::PermissionRequest, Some("t4")).await;
    setup
        .enter_is_the_users("a second dialog on one verdict")
        .await;
}

/// The owner's word holds where it can: what the agent asks of its own goes
/// on being answered by a client. The production change this fails for: the
/// rule above holding a dialog back that Mimir's hook cannot have caused: one
/// about a tool it is not asked about, one in a pane where it never checked
/// anything, or the notice that tells the same dialog a second time.
#[tokio::test]
async fn a_dialog_mimirs_hook_cannot_have_caused_stays_the_agents_own() {
    // A tool the hook is not asked about, where it checks.
    let setup = Setup::new().await;
    setup.works().await;
    setup.verdict(Verdict::NONE).await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook(E::PostToolUse, Some("t1")).await;
    setup
        .hook_about(SESSION, "WebFetch", E::PermissionRequest, Some("t2"))
        .await;
    assert_eq!(setup.front().await, claude(), "a tool that is not checked");

    // A pane whose agent has no checking hook of Mimir's.
    let setup = Setup::new().await;
    setup.works().await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook(E::PermissionRequest, Some("t1")).await;
    assert_eq!(setup.front().await, claude(), "no checking hook");

    // The notice of the dialog, behind the dialog itself.
    let setup = Setup::new().await;
    setup.works().await;
    setup.let_be("t1").await;
    setup.hook(E::PermissionRequest, Some("t1")).await;
    let notice = HookEvent {
        session_id: Some(SESSION.to_owned()),
        notification_type: Some("permission_prompt".to_owned()),
        ..HookEvent::named(E::Notification)
    };
    let told = Envelope::HookEvent {
        pane: setup.pane,
        mark: PaneMark::parse("0123456789abcdef0123456789abcdef").expect("a mark"),
        event: notice.neutral(),
        at_ms: 1,
        sender: None,
    };
    assert!(setup.core.envelopes.send(told).await.is_ok());
    assert_eq!(
        setup.front().await,
        claude(),
        "the notice of the same dialog"
    );
}

/// Finding M1 of the review of `w-sec2`: an agent that was started again in
/// its pane is of another session than the one the pane is known for, for
/// minutes. The production change this fails for: the look at a dialog nobody
/// told of coming after the events of another session were sorted out.
#[tokio::test]
async fn a_dialog_of_another_session_in_the_pane_is_looked_at_too() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.verdict(Verdict::NONE).await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook(E::PostToolUse, Some("t1")).await;
    assert_eq!(setup.front().await, claude());
    let other = "9c1d7e2f-5a43-4f0e-9d2a-6c1e8f3b2a11";
    setup.hook_of(other, E::PreToolUse, Some("t2")).await;
    setup.hook_of(other, E::PermissionRequest, Some("t2")).await;
    setup.enter_is_the_users("another session").await;
}

/// Finding L6 of the review of `w-sec2`. The production change this fails
/// for: a notice being passed over where the line of its dialog was lost.
#[tokio::test]
async fn a_notice_that_is_the_first_word_of_a_dialog_counts_like_it() {
    let setup = Setup::new().await;
    setup.works().await;
    setup.verdict(Verdict::NONE).await;
    setup.hook(E::PreToolUse, Some("t1")).await;
    setup.hook(E::PostToolUse, Some("t1")).await;
    setup.hook(E::PreToolUse, Some("t2")).await;
    let notice = HookEvent {
        session_id: Some(SESSION.to_owned()),
        notification_type: Some("permission_prompt".to_owned()),
        ..HookEvent::named(E::Notification)
    };
    let told = Envelope::HookEvent {
        pane: setup.pane,
        mark: mark(),
        event: notice.neutral(),
        at_ms: 1,
        sender: None,
    };
    assert!(setup.core.envelopes.send(told).await.is_ok());
    setup.enter_is_the_users("the notice alone").await;
}

const HOST: &str = "0123456789abcdef0123456789abcdef";

fn mark() -> PaneMark {
    PaneMark::parse("0123456789abcdef0123456789abcdef").expect("a mark")
}

/// A host whose profile has the hooks report, and `check` too. What stands
/// in its settings was read (`Some`: whether a checking hook does) or not.
fn host(check: bool, seen: Option<bool>) -> Arc<SshHost> {
    let profile = SshProfile {
        id: HOST.to_owned(),
        host: "runner.invalid".to_owned(),
        user: "agent".to_owned(),
        hooks: true,
        hooks_check: check,
        ..SshProfile::default()
    };
    let client = SshClient::for_user("/nonexistent/control".into());
    let host = SshHost::new(profile, client).expect("a host");
    let mut settings = HostSettings {
        home: "/home/agent".to_owned(),
        claude_found: true,
        file: HostFile::Missing,
        backup: HostFile::Missing,
    };
    if let Some(stands) = seen {
        if stands {
            let sender = HookSender {
                kind: HookSenderKind::Perl,
                path: "/usr/bin/perl".to_owned(),
            };
            let checking = Checking::With(&sender, HostAgents::Personal);
            let change = HostHooksChange::SetUp;
            let planned = plan_checked("p", "t", change, &settings, Some(&sender), checking);
            let written = planned.expect("a plan").after.expect("a file");
            settings.file = HostFile::Regular(written);
        }
        host.note_checks(&settings);
    }
    Arc::new(host)
}

impl Setup {
    async fn on_host(&self, host: Arc<SshHost>) {
        let told = Envelope::OnHost(self.pane, host, mark());
        assert!(self.core.envelopes.send(told).await.is_ok());
    }

    /// Whether the core has a question of the hook in its books.
    async fn asking(&self) -> bool {
        self.whose().await.1
    }

    async fn is_the_users(&self) -> bool {
        self.whose().await.0
    }

    async fn whose(&self) -> (bool, bool) {
        let (reply, answer) = oneshot::channel();
        let asked = Envelope::IsTheUsers(self.pane, reply);
        assert!(self.core.envelopes.send(asked).await.is_ok());
        answer.await.expect("an answer")
    }

    /// What the reporting hook on the host says of the agent.
    /// Nothing of a host names a tool (`AgentEvent::fits_host_command`); an
    /// older command there names nothing at all.
    async fn remote(&self, name: E) {
        self.remote_of(None, name, None, None).await;
    }

    async fn remote_of(
        &self,
        session: Option<&str>,
        name: E,
        call: Option<&str>,
        agent: Option<&str>,
    ) {
        let event = HookEvent {
            session_id: session.map(str::to_owned),
            tool_use_id: call.map(str::to_owned),
            agent_id: agent.map(str::to_owned),
            ..HookEvent::named(name)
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
}

#[cfg(test)]
#[path = "question_doubt_tests.rs"]
mod question_doubt;
