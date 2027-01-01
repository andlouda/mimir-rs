//! A line that holds a call, from the line to its answer (`docs/SPEC.md`,
//! "Mimir fragt im eigenen Fenster: halten statt fragen"). The core is
//! stood in for: what it is asked to hold and what it is told is kept.

use std::sync::Mutex;

use tokio::sync::oneshot;

use super::*;
use crate::core::held_calls::Who;
use crate::guard::Call;
use crate::seal::{MemorySeals, Seals};

const MARK: &str = "0123456789abcdef0123456789abcdef";
const PROJECT: &str = "/home/dev/project";
/// Long enough that no test runs into it by accident.
const LONG: Duration = Duration::from_secs(30);

/// What the core was asked to hold: the pane, the rule, whether only the
/// user may say yes, and the text.
type Kept = (PaneId, &'static str, bool, String);

/// The core of a test.
#[derive(Default)]
struct Core {
    /// It holds nothing, with this word.
    refuses: Option<&'static str>,
    /// How every question ends at once; `None`: it stands until the test
    /// ends it, or for ever.
    ends: Option<Ended>,
    puts: Mutex<Vec<Kept>>,
    overs: Mutex<Vec<(u64, Unanswered)>>,
    /// Where the test ends a question that stands.
    standing: Mutex<Option<oneshot::Sender<Ended>>>,
    /// Where whoever answered hears whether the entry is in the log.
    written: Mutex<Option<oneshot::Receiver<bool>>>,
    /// For each question the core was asked to hold: the id of the call it
    /// also stands in the terminal for, if it does.
    terminals: Mutex<Vec<Option<String>>>,
    /// The answers to such questions the core was told of, once their
    /// entries were written: the pane, the call, and yes or no.
    answers: Mutex<Vec<(PaneId, String, bool)>>,
    /// The calls the core was told that their hook waits with.
    holding: Mutex<Vec<(PaneId, String)>>,
    /// The calls the core was told to press no key for.
    distrusted: Mutex<Vec<(PaneId, String)>>,
}

impl Holds for Core {
    fn hold(&self, put: Put) -> Reply<'_, Result<Waiting, &'static str>> {
        Box::pin(async move {
            if let Some(why) = self.refuses {
                return Err(why);
            }
            let kept = (put.pane, put.rule, put.only_user, put.what.clone());
            self.puts.lock().unwrap().push(kept);
            self.terminals.lock().unwrap().push(put.terminal.clone());
            let (answer, heard) = oneshot::channel();
            match self.ends {
                Some(ended) => {
                    let _ = answer.send(ended);
                }
                None => *self.standing.lock().unwrap() = Some(answer),
            }
            let (written, is_written) = oneshot::channel();
            *self.written.lock().unwrap() = Some(is_written);
            Ok(Waiting {
                question: 7,
                answer: heard,
                written,
            })
        })
    }

    fn over(&self, question: u64, why: Unanswered) -> Reply<'_, ()> {
        Box::pin(async move {
            self.overs.lock().unwrap().push((question, why));
        })
    }

    fn holds(&self, pane: PaneId, call: String) -> Reply<'_, ()> {
        Box::pin(async move {
            self.holding.lock().unwrap().push((pane, call));
        })
    }

    fn distrust(&self, pane: PaneId, call: String) -> Reply<'_, ()> {
        Box::pin(async move {
            self.distrusted.lock().unwrap().push((pane, call));
        })
    }

    fn answered(&self, pane: PaneId, call: String, yes: bool) -> Reply<'_, ()> {
        Box::pin(async move {
            self.answers.lock().unwrap().push((pane, call, yes));
        })
    }
}

/// A checker where no vault ever was. The seals of the process are those of
/// whichever test set them first.
fn without_a_vault() -> Checker {
    Checker::with_seals(None, Seals::default())
}

fn bash(command: &str) -> Call {
    Call {
        tool: "Bash",
        fields: vec![("command", command.to_owned())],
    }
    .in_directory(Some(PROJECT))
    .at_homes(["/home/dev"])
}

/// The line the hook sends for a command it holds, without its line break.
fn hold_line(command: &str, rule: &str) -> Vec<u8> {
    let mut line = bash(command)
        .hold_line(MARK, Some("default"), rule, Some("toolu_01ABC"), &[])
        .expect("a line");
    line.pop();
    line
}

/// What came of one line.
struct Served {
    /// The line was one that holds a call.
    held: bool,
    /// What the hook read, to the end of its connection.
    said: String,
    /// The words of the entries in the log, the oldest first.
    logged: Vec<String>,
    /// The caller still has its place at the socket.
    place_kept: bool,
}

/// Serves `line` for a hook that waits for its answer. `found`: what the
/// look for the pane of its mark gives.
async fn serve_line(
    core: &Core,
    checker: &Checker,
    line: &[u8],
    found: Found,
    patience: Duration,
) -> Served {
    let place = tempfile::tempdir().unwrap();
    let log = Arc::new(AuditLog::open(place.path()).unwrap());
    let (mut stream, mut hook) = UnixStream::pair().unwrap();
    let serving = Serving {
        checker,
        profile: None,
        log: &log,
        core,
        patience,
    };
    let mut place_at_socket = Some(());
    let find_pane = |_mark: PaneMark| async move { found };
    let held = serve(line, &mut stream, find_pane, &serving, &mut place_at_socket).await;
    drop(stream);
    let mut said = String::new();
    let _ = hook.read_to_string(&mut said).await;
    let logged = log
        .recent(100)
        .unwrap()
        .entries
        .iter()
        .map(|entry| entry.tool.clone())
        .collect();
    Served {
        held,
        said,
        logged,
        place_kept: place_at_socket.is_some(),
    }
}

fn pane() -> Found {
    Found::Pane(PaneId(3))
}

/// The production change this fails for: a yes of somebody who may not
/// reaching the hook as the one word, the question standing without its
/// entry in the log, or the place at the socket kept while it stands.
#[tokio::test]
async fn a_yes_reaches_the_hook_with_both_entries_in_the_log() {
    let core = Core {
        ends: Some(Ended::Yes(Who::User)),
        ..Core::default()
    };
    let checker = without_a_vault();
    let line = hold_line("rm -rf build", "rm");
    let served = serve_line(&core, &checker, &line, pane(), LONG).await;
    assert!(served.held);
    assert_eq!(served.said, "yes\n");
    assert_eq!(served.logged, ["hook_held", "hook_held_yes_user"]);
    assert!(!served.place_kept);
    let puts = core.puts.lock().unwrap();
    assert_eq!(puts.len(), 1);
    assert_eq!(puts[0].0, PaneId(3));
    assert_eq!(puts[0].1, "rm");
    assert_eq!(puts[0].3, "rm -rf build");
    // The core knows that this hook asks nothing in the terminal: once its
    // question ended by an answer.
    let holding = core.holding.lock().unwrap().clone();
    assert_eq!(holding, [(PaneId(3), "toolu_01ABC".to_owned())]);
    // Nothing of the call is in the log.
    assert!(core.overs.lock().unwrap().is_empty());
}

/// The production change this fails for: a no, or an end without an
/// answer, reaching the hook as anything but a no with its word.
#[tokio::test]
async fn everything_but_a_yes_reaches_the_hook_as_a_no() {
    for (ended, said, word) in [
        (Ended::No(Who::User), "no refused\n", "hook_held_no_user"),
        (
            Ended::No(Who::Client),
            "no refused\n",
            "hook_held_no_client",
        ),
        (
            Ended::Without(Unanswered::Pane),
            "no no_pane\n",
            "hook_held_no_pane",
        ),
        (
            Ended::Without(Unanswered::Vault),
            "no vault_locked\n",
            "hook_held_no_vault",
        ),
    ] {
        let core = Core {
            ends: Some(ended),
            ..Core::default()
        };
        let checker = without_a_vault();
        let line = hold_line("rm -rf build", "rm");
        let served = serve_line(&core, &checker, &line, pane(), LONG).await;
        assert_eq!(served.said, said, "{ended:?}");
        assert_eq!(served.logged, ["hook_held", word], "{ended:?}");
    }
}

/// The production change this fails for: a question nobody answers
/// standing for ever, or ending as a yes; the core not hearing that it is
/// over.
#[tokio::test]
async fn without_an_answer_in_time_it_is_a_no_and_the_core_hears_it() {
    let core = Core::default();
    let checker = without_a_vault();
    let line = hold_line("rm -rf build", "rm");
    let patience = Duration::from_millis(200);
    let served = serve_line(&core, &checker, &line, pane(), patience).await;
    assert_eq!(served.said, "no time\n");
    assert_eq!(served.logged, ["hook_held", "hook_held_no_time"]);
    assert_eq!(*core.overs.lock().unwrap(), [(7, Unanswered::Time)]);
}

/// The production change this fails for: a core that is gone, or lets go
/// of the question without a word, being read as a yes or waited for.
#[tokio::test]
async fn a_core_that_is_gone_or_holds_nothing_is_a_no() {
    for why in ["gone", "busy", "no_pane", "vault_locked"] {
        let core = Core {
            refuses: Some(why),
            ..Core::default()
        };
        let checker = without_a_vault();
        let line = hold_line("rm -rf build", "rm");
        let served = serve_line(&core, &checker, &line, pane(), LONG).await;
        assert_eq!(served.said, format!("no {why}\n"));
        assert_eq!(served.logged, ["hook_held", "hook_held_refused"], "{why}");
    }
    // It took the question and then let go of it.
    let core = Core::default();
    let checker = without_a_vault();
    let line = hold_line("rm -rf build", "rm");
    let serving = serve_line(&core, &checker, &line, pane(), LONG);
    tokio::pin!(serving);
    let served = loop {
        tokio::select! {
            served = &mut serving => break served,
            () = tokio::time::sleep(Duration::from_millis(20)) => {
                drop(core.standing.lock().unwrap().take());
            }
        }
    };
    assert_eq!(served.said, "no gone\n");
    assert_eq!(served.logged, ["hook_held", "hook_held_no_gone"]);
}

/// The production change this fails for: a vault that is locked while a
/// question stands not ending it, or one that is locked already having a
/// question put at all.
#[tokio::test]
async fn a_vault_that_locks_ends_what_is_held() {
    let vault = MemorySeals::open();
    let checker = Checker::with_seals(None, Seals::new(vault.clone()));
    let core = Core::default();
    let line = hold_line("rm -rf build", "rm");
    let serving = serve_line(&core, &checker, &line, pane(), LONG);
    tokio::pin!(serving);
    let served = loop {
        tokio::select! {
            served = &mut serving => break served,
            () = tokio::time::sleep(Duration::from_millis(50)) => vault.lock(),
        }
    };
    assert_eq!(served.said, "no vault_locked\n");
    assert_eq!(served.logged, ["hook_held", "hook_held_no_vault"]);
    assert_eq!(*core.overs.lock().unwrap(), [(7, Unanswered::Vault)]);

    // Locked from the start: nothing is put to anybody.
    let locked = Checker::with_seals(None, Seals::new(MemorySeals::locked()));
    let core = Core::default();
    let served = serve_line(&core, &locked, &line, pane(), LONG).await;
    assert_eq!(served.said, "no vault_locked\n");
    assert_eq!(served.logged, ["hook_held_refused"]);
    assert!(core.puts.lock().unwrap().is_empty());
}

/// The production change this fails for: the hook's word being taken for
/// the verdict. What the core denies is never put to anybody, whatever rule
/// the line names.
#[tokio::test]
async fn what_the_core_denies_is_never_put_to_anybody() {
    let core = Core {
        ends: Some(Ended::Yes(Who::User)),
        ..Core::default()
    };
    let checker = without_a_vault();
    let line = hold_line("cat ~/.ssh/id_ed25519", "rm");
    let served = serve_line(&core, &checker, &line, pane(), LONG).await;
    assert!(served.held);
    assert_eq!(served.said, "no denied\n");
    assert!(core.puts.lock().unwrap().is_empty());
    assert_eq!(served.logged, ["hook_check"]);
}

/// The production change this fails for: a question for a pane that is not
/// proven, or a line that says `hold` and is no such line, being put.
#[tokio::test]
async fn no_pane_and_no_line_hold_nothing() {
    let checker = without_a_vault();
    let line = hold_line("rm -rf build", "rm");
    for found in [Found::Nobody, Found::Unknown, Found::NotProven(PaneId(3))] {
        let core = Core::default();
        let served = serve_line(&core, &checker, &line, found, LONG).await;
        assert_eq!(served.said, "no no_pane\n", "{found:?}");
        assert!(core.puts.lock().unwrap().is_empty());
    }
    let core = Core::default();
    for broken in [
        &br#"{"v":1,"mark":"0123456789abcdef0123456789abcdef","hold":{"rule":"rm"}}"#[..],
        br#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"ls"}},"hold":"rm"}"#,
        br#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"ls"}},"hold":{"rule":"bogus"}}"#,
        br#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"ls"}},"hold":{"rule":"rm","more":1}}"#,
    ] {
        let served = serve_line(&core, &checker, broken, pane(), LONG).await;
        assert!(served.held);
        assert_eq!(served.said, "no check_failed\n");
    }
    assert!(core.puts.lock().unwrap().is_empty());
}

/// The production change this fails for: a line that holds nothing being
/// taken here, or losing its place at the socket.
#[tokio::test]
async fn a_line_that_holds_nothing_is_left_to_the_other_readers() {
    let core = Core::default();
    let checker = without_a_vault();
    let check = bash("rm -rf build").check_line(Some(MARK));
    for line in [
        &check[..check.len() - 1],
        br#"{"v":1,"mark":"0123456789abcdef0123456789abcdef","event":{"hook_event_name":"Stop"}}"#,
        b"no json",
    ] {
        let served = serve_line(&core, &checker, line, pane(), LONG).await;
        assert!(!served.held);
        assert_eq!(served.said, "");
        assert!(served.logged.is_empty());
        assert!(served.place_kept);
    }
}

/// The production change this fails for: an AI client being let say yes to
/// a question of the fixed core, being kept from one outside of it, or
/// being let say yes where it cannot be said which of the user's patterns
/// hold.
#[tokio::test]
async fn everything_but_the_fixed_core_is_for_clients() {
    let ends = Some(Ended::No(Who::User));
    for (command, rule, only_user) in [
        ("rm -rf build", "rm", false),
        ("ssh build@host uptime", "remote", false),
        ("sudo ls", "sudo", false),
        ("git push --force", "force_push", false),
        ("rm -rf /", "rm", true),
        ("rm -rf ~", "rm", true),
        ("rm -rf ../other", "rm", true),
        ("cd / && rm -rf etc", "rm", true),
        ("find . -delete", "delete", true),
    ] {
        let core = Core {
            ends,
            ..Core::default()
        };
        let checker = without_a_vault();
        let line = hold_line(command, rule);
        serve_line(&core, &checker, &line, pane(), LONG).await;
        let puts = core.puts.lock().unwrap();
        assert_eq!(puts.len(), 1, "{command}");
        assert_eq!(puts[0].2, only_user, "{command}");
    }
    // The hook asks for a reason the core does not see (another Mimir said
    // so, or something failed): the user's alone.
    let core = Core {
        ends,
        ..Core::default()
    };
    let checker = without_a_vault();
    let line = hold_line("ls -la", "mimir_late");
    serve_line(&core, &checker, &line, pane(), LONG).await;
    assert_eq!(core.puts.lock().unwrap()[0].1, "mimir_late");
    assert!(core.puts.lock().unwrap()[0].2);
    // Where it cannot be said which patterns hold, nothing is for clients.
    let core = Core {
        ends,
        ..Core::default()
    };
    let blind = Checker {
        blind: true,
        ..without_a_vault()
    };
    let line = hold_line("rm -rf build", "rm");
    serve_line(&core, &blind, &line, pane(), LONG).await;
    assert!(core.puts.lock().unwrap()[0].2);
}

/// The production change this fails for: whoever answered hearing
/// "answered" before the entry of the answer is in the log, or with an
/// entry that could not be written (finding L2 of the review of `w-ask`).
#[tokio::test]
async fn whoever_answered_hears_it_with_the_entry_and_not_before() {
    use crate::core::held_calls::written_outcome;
    use mimir_proto::HeldOutcome;
    let core = Core {
        ends: Some(Ended::Yes(Who::User)),
        ..Core::default()
    };
    let checker = without_a_vault();
    let line = hold_line("rm -rf build", "rm");
    let served = serve_line(&core, &checker, &line, pane(), LONG).await;
    assert_eq!(served.said, "yes\n");
    assert_eq!(served.logged.last().unwrap(), "hook_held_yes_user");
    let written = core.written.lock().unwrap().take().unwrap();
    assert_eq!(written_outcome(written).await, HeldOutcome::Answered);

    // A hook server that let go of the question without writing: the answer
    // did not count.
    let (gone, written) = oneshot::channel::<bool>();
    drop(gone);
    assert_eq!(written_outcome(written).await, HeldOutcome::NotWritten);
    let (unwritten, written) = oneshot::channel();
    unwritten.send(false).unwrap();
    assert_eq!(written_outcome(written).await, HeldOutcome::NotWritten);
}

/// The production change this fails for: an answer that is there when the
/// time runs out in the same moment being logged and told as "time".
#[tokio::test]
async fn an_answer_that_is_there_counts_before_the_time() {
    let core = Core {
        ends: Some(Ended::Yes(Who::User)),
        ..Core::default()
    };
    let checker = without_a_vault();
    let line = hold_line("rm -rf build", "rm");
    for _ in 0..10 {
        let served = serve_line(&core, &checker, &line, pane(), Duration::ZERO).await;
        assert_eq!(served.said, "yes\n");
        assert!(core.overs.lock().unwrap().is_empty());
    }
}

/// The production change this fails for: held calls being judged past the
/// rate that bounds the checks of a pane (finding L3 of the review of
/// `w-ask`).
#[tokio::test]
async fn held_calls_count_against_the_rate_of_the_checks() {
    let core = Core {
        ends: Some(Ended::No(Who::User)),
        ..Core::default()
    };
    let checker = without_a_vault();
    let now = std::time::Instant::now();
    // The room of this second is taken.
    while checker.takes_one(Some(PaneId(3))) {}
    if now.elapsed() < Duration::from_millis(900) {
        let line = hold_line("rm -rf build", "rm");
        let served = serve_line(&core, &checker, &line, pane(), LONG).await;
        assert_eq!(served.said, "no busy\n");
        assert_eq!(served.logged, ["hook_held_refused"]);
        assert!(core.puts.lock().unwrap().is_empty());
    }
}

/// The production change this fails for: a call with fields the window does
/// not show, or with a text that is cut, being one an AI client may say yes
/// to; or the names of those fields not reaching the window (finding M3 of
/// the review of `w-ask`).
#[tokio::test]
async fn a_call_the_window_cannot_show_whole_is_kept_for_the_user() {
    let core = Core {
        ends: Some(Ended::No(Who::User)),
        ..Core::default()
    };
    let checker = without_a_vault();
    let plain = hold_line("rm -rf build", "rm");
    serve_line(&core, &checker, &plain, pane(), LONG).await;
    assert!(!core.puts.lock().unwrap()[0].2, "a plain rm is a client's");

    let more = vec!["dangerouslyDisableSandbox".to_owned()];
    let mut line = bash("rm -rf build")
        .hold_line(MARK, Some("default"), "rm", None, &more)
        .expect("a line");
    line.pop();
    serve_line(&core, &checker, &line, pane(), LONG).await;
    assert!(core.puts.lock().unwrap()[1].2);

    let put = Put::of(&bash("rm -rf build"), PaneId(3), "rm", false, LONG);
    assert!(!put.only_user);
    assert_eq!(put.directory.as_deref(), Some(PROJECT));
    let put = put.with_more(more.clone());
    assert!(put.only_user);
    assert_eq!(put.more, more);
    let long = format!("rm -rf {}", "a".repeat(crate::core::held_calls::MAX_SHOWN));
    let cut = Put::of(&bash(&long), PaneId(3), "rm", false, LONG);
    assert!(cut.cut && cut.only_user);

    // A name that is none is no line that holds.
    let text = String::from_utf8(plain.clone()).unwrap();
    let bad = text.replacen("\"hold\":{", "\"hold\":{\"more\":[\"a b\"],", 1);
    assert_ne!(bad, text);
    let served = serve_line(&core, &checker, bad.as_bytes(), pane(), LONG).await;
    assert_eq!(served.said, "no check_failed\n");
}

/// The line of a hook with these words beside the call, without its line
/// break.
fn line_with(command: &str, id: Option<&str>, words: mimir_judge::call::HoldWords) -> Vec<u8> {
    let mut line = bash(command)
        .hold_line_with(MARK, Some("default"), "rm", id, &[], words)
        .expect("a line");
    line.pop();
    line
}

/// The production change this fails for: the hook's own word "kept" not
/// keeping a question for the user that the core would give a client
/// (finding M4 of the review of `w-ask`: only the hook knows the path of
/// its program), or a word that is anything but `true` being read.
#[tokio::test]
async fn the_hooks_word_keeps_a_question_for_the_user_and_never_frees_one() {
    use mimir_judge::call::HoldWords;
    let core = Core {
        ends: Some(Ended::No(Who::User)),
        ..Core::default()
    };
    let checker = without_a_vault();
    let kept = HoldWords {
        kept: true,
        asks: false,
    };
    // For the core an `rm` below the working directory: a client's.
    let plain = line_with("rm -rf build", Some("toolu_01ABC"), HoldWords::default());
    serve_line(&core, &checker, &plain, pane(), LONG).await;
    assert!(!core.puts.lock().unwrap()[0].2);
    let line = line_with("rm -rf build", Some("toolu_01ABC"), kept);
    serve_line(&core, &checker, &line, pane(), LONG).await;
    assert!(core.puts.lock().unwrap()[1].2, "the hook keeps it");
    // What the core keeps, no word of the hook frees: there is no such word.
    let text = String::from_utf8(line).unwrap();
    for bad in ["\"kept\":false", "\"kept\":1", "\"kept\":\"true\""] {
        let bad = text.replacen("\"kept\":true", bad, 1);
        assert_ne!(bad, text);
        let served = serve_line(&core, &checker, bad.as_bytes(), pane(), LONG).await;
        assert_eq!(served.said, "no check_failed\n", "{bad}");
    }
    assert_eq!(core.puts.lock().unwrap().len(), 2);
}

/// The production change this fails for: the hook of a call it does not
/// hold (`asks`) being answered with a yes or a no; the same question not
/// standing in the window as the core judged it; the core hearing of an
/// answer before its entry is written; a question for a call without an id,
/// one the core denies, or while a vault waits; or a line of a host that
/// asks for a yes being served.
#[tokio::test]
async fn a_call_asked_about_in_the_terminal_gets_the_same_question_and_no_yes() {
    use mimir_judge::call::HoldWords;
    let core = Core {
        ends: Some(Ended::Yes(Who::User)),
        ..Core::default()
    };
    let checker = without_a_vault();
    let asks = HoldWords {
        kept: false,
        asks: true,
    };
    let line = line_with("rm -rf build", Some("toolu_01ABC"), asks);
    let served = serve_line(&core, &checker, &line, pane(), LONG).await;
    assert!(served.held, "the line is taken");
    assert_eq!(served.said, "noted\n");
    // The same question stands in the window, under the id of the call, as
    // one a client may answer; the hook heard "noted" and no yes.
    assert_eq!(core.puts.lock().unwrap().len(), 1);
    assert!(!core.puts.lock().unwrap()[0].2);
    let terminals = core.terminals.lock().unwrap().clone();
    assert_eq!(terminals, [Some("toolu_01ABC".to_owned())]);
    // Answered in Mimir: the entry first, and then the core hears of it.
    assert_eq!(served.logged, ["hook_held", "hook_held_yes_user"]);
    let answers = core.answers.lock().unwrap().clone();
    assert_eq!(answers, [(PaneId(3), "toolu_01ABC".to_owned(), true)]);
    // This hook asks there: the core is not told that it waits.
    assert!(core.holding.lock().unwrap().is_empty());

    // Kept by the hook's word, by the core's own look, or by fields nobody
    // sees: noted as the user's alone.
    let both = HoldWords {
        kept: true,
        asks: true,
    };
    let by_hook = line_with("rm -rf build", Some("t2"), both);
    serve_line(&core, &checker, &by_hook, pane(), LONG).await;
    let by_core = line_with("rm -rf ~", Some("t3"), asks);
    serve_line(&core, &checker, &by_core, pane(), LONG).await;
    let more = vec!["run_in_background".to_owned()];
    let mut unseen = bash("rm -rf build")
        .hold_line_with(MARK, Some("default"), "rm", Some("t4"), &more, asks)
        .expect("a line");
    unseen.pop();
    serve_line(&core, &checker, &unseen, pane(), LONG).await;
    let puts = core.puts.lock().unwrap().clone();
    assert_eq!(puts.len(), 4);
    for put in &puts[1..] {
        assert!(put.2, "{}", put.3);
    }

    // No id, a call the core denies, a pane nobody proved, a vault that
    // waits: nothing is noted, and nothing is held either.
    let without_id = line_with("rm -rf build", None, asks);
    serve_line(&core, &checker, &without_id, pane(), LONG).await;
    let denied = line_with("cat ~/.ssh/id_ed25519", Some("t5"), asks);
    serve_line(&core, &checker, &denied, pane(), LONG).await;
    let unproven = Found::NotProven(PaneId(3));
    serve_line(&core, &checker, &line, unproven, LONG).await;
    let locked = Checker::with_seals(None, Seals::new(MemorySeals::locked()));
    serve_line(&core, &locked, &line, pane(), LONG).await;
    assert_eq!(core.puts.lock().unwrap().len(), 4);
    assert_eq!(core.answers.lock().unwrap().len(), 4);

    // A line of a host that asks for a yes is none of Mimir's scripts: no
    // question, and no yes for whoever sent it.
    let place = tempfile::tempdir().unwrap();
    let log = Arc::new(AuditLog::open(place.path()).unwrap());
    let (mut stream, mut hook) = UnixStream::pair().unwrap();
    let serving = Serving {
        checker: &checker,
        profile: Some("0123456789abcdef0123456789abcdef"),
        log: &log,
        core: &core,
        patience: LONG,
    };
    let holds = hold_line("rm -rf build", "rm");
    let mut slot = Some(());
    let find_pane = |_mark: PaneMark| async move { pane() };
    assert!(serve(&holds, &mut stream, find_pane, &serving, &mut slot).await);
    drop(stream);
    let mut said = String::new();
    let _ = hook.read_to_string(&mut said).await;
    assert_eq!(said, "no check_failed\n");
    assert_eq!(core.puts.lock().unwrap().len(), 4);
    // The same host telling of a call it asks about is taken.
    let (mut stream, _hook) = UnixStream::pair().unwrap();
    let mut slot = Some(());
    let find_pane = |_mark: PaneMark| async move { pane() };
    let asks = line_with("rm -rf build", Some("t9"), asks);
    assert!(serve(&asks, &mut stream, find_pane, &serving, &mut slot).await);
    assert_eq!(core.puts.lock().unwrap().len(), 5);
}

/// The production change this fails for: the end of the hook's connection
/// (the user ended the wait in Claude Code) leaving its question standing.
#[tokio::test]
async fn a_hook_that_is_gone_ends_its_question() {
    let core = Core::default();
    let checker = without_a_vault();
    let place = tempfile::tempdir().unwrap();
    let log = Arc::new(AuditLog::open(place.path()).unwrap());
    let (mut stream, hook) = UnixStream::pair().unwrap();
    let serving = Serving {
        checker: &checker,
        profile: None,
        log: &log,
        core: &core,
        patience: LONG,
    };
    let line = hold_line("rm -rf build", "rm");
    let mut place_at_socket = Some(());
    let find_pane = |_mark: PaneMark| async move { pane() };
    let serving = serve(
        &line,
        &mut stream,
        find_pane,
        &serving,
        &mut place_at_socket,
    );
    tokio::pin!(serving);
    let mut hook = Some(hook);
    loop {
        tokio::select! {
            held = &mut serving => {
                assert!(held);
                break;
            }
            () = tokio::time::sleep(Duration::from_millis(50)) => drop(hook.take()),
        }
    }
    assert_eq!(*core.overs.lock().unwrap(), [(7, Unanswered::HookGone)]);
    // Whoever made that connection can end it at once: nothing is taken from it
    // (finding L3 of the review of `bd596304..f0f1eb83`).
    assert!(core.holding.lock().unwrap().is_empty());
}
