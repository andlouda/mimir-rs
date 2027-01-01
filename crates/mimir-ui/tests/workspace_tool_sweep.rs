//! What the window asks of the core when it carries a tool out: for every
//! tool of the control interface, never the vault, a key, the hooks, the
//! record's switches, a profile or anything else that is on the list of
//! exceptions from the rule of tools (`docs/SPEC.md`, "Ausnahmen von der
//! Werkzeugregel"; CLAUDE.md: "der Vault darf nicht angelangt werden").
//!
//! The gate in the core hands the window a tool that passed its checks;
//! the window is where a tool turns into requests to the core. The sweeps
//! of the gate (`mimir-core/tests/seals.rs`, `pane_level.rs`,
//! `open_links.rs`, `approval_sets.rs`, `simple_commands.rs`,
//! `ssh_key_login.rs`) prove that the gate itself changes nothing that
//! gives a right and hands the window exactly the call. This is the other
//! half: the real window, a core that writes down every request, and every
//! tool in a call that names panes and a profile the window has
//! (audit of the test quality, finding TQ-3: before, "no tool reaches the
//! vault" was tested by the names of the tools).
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

// One realistic call of every tool, shared with the sweeps of the core.
#[path = "../../mimir-core/tests/support/tool_sweep.rs"]
mod tool_sweep;

/// The requests a tool, or the window on its own rounds while a tool is
/// carried out, may send to the core: what acts on panes, sessions and
/// forwards as the tools are meant to, and what reads a state to show it
/// in the window. Nothing of what such a request answers is in a
/// `Carried`; what goes back to a client is typed there.
const MAY_BE_ASKED: [&str; 55] = [
    "OpenPane",
    // In a box and in nothing else (`tests/workspace_runtimes.rs`).
    "OpenPaneIn",
    "PaneRuntimes",
    "ReopenPane",
    "SessionDirectories",
    "SessionMade",
    "ClosePane",
    "DetachPane",
    "Input",
    "Paste",
    "PasteAsText",
    "Resize",
    "ReadPane",
    "ListPanes",
    "Agent",
    "Agents",
    "PaneBranches",
    "PaneForegrounds",
    "PaneLoads",
    "PaneRemote",
    "ShellWaits",
    "ListSessions",
    "ListSessionsWithoutPane",
    "DescribeSessionsWithoutPane",
    "EndSession",
    "ListHostSessions",
    "ListSessionsOnHost",
    "DescribeSessionsOnHost",
    "HostConnected",
    "EndHostSession",
    "Host",
    "ListProfiles",
    "ListKeys",
    "KnownHosts",
    "ChangedHostKey",
    "Vault",
    "VaultLocking",
    "VaultWays",
    "HardwareKey",
    "VaultHealth",
    "SecretSources",
    "KeyringEntries",
    "OpenSshPane",
    "TmuxOffer",
    "ListHostHooks",
    "HostHooksFile",
    "ListChecks",
    "ReadRecord",
    "RecordStatus",
    "ListForwards",
    "AddForward",
    "RemoveForward",
    "ListSshKeys",
    "AgentSessions",
    "IsolatedPaneRecords",
];

/// The requests no tool may cause, each with what it would reach.
const NEVER_ASKED: [(&str, &str); 55] = [
    ("SetPaneRuntime", "the boxes of all panes to come"),
    ("SetUpVault", "the vault"),
    ("UnlockVault", "the vault"),
    ("LockVault", "the vault"),
    ("SetVaultAutoLock", "the vault"),
    ("StoreSecret", "the vault"),
    ("ForgetSecret", "the vault"),
    ("UnlockVaultWithKey", "the vault"),
    ("ProveForVaultKey", "the vault"),
    ("ForgetVaultProof", "the vault"),
    ("SetMasterByKey", "the vault"),
    ("AddVaultKey", "the vault"),
    ("RemoveVaultWay", "the vault"),
    ("KeepOnlyVaultWays", "the vault"),
    ("ChangeMasterPassword", "the vault"),
    ("AnswerForNewVaultKey", "the vault"),
    ("TakeOverVault", "the vault"),
    ("DeleteVault", "the vault"),
    ("ConfirmVaultGone", "the vault"),
    ("OpenVaultUnprotected", "the vault"),
    ("StartSealsAnew", "the seals"),
    ("MakeRecordKeyAnew", "the record of the agents"),
    ("ExportVault", "the vault"),
    ("ReadVaultExport", "the vault"),
    ("ImportVault", "the vault"),
    ("MakeVaultSshKey", "the keys"),
    ("MakeHardwareSshKey", "the keys"),
    ("DeleteSshKey", "the keys"),
    ("PlanHostHooks", "the hooks"),
    ("ApplyHostHooks", "the hooks"),
    ("DeleteRecord", "the record of the agents"),
    ("SealRecord", "the record of the agents"),
    ("SealPlainRecord", "the record of the agents"),
    ("RemovePlainRecord", "the record of the agents"),
    ("SetLocalRecordLevel", "the record of the agents"),
    ("KeepIsolation", "the isolation of a pane"),
    ("FromIsolatedPane", "which panes are isolated"),
    // The gate asks these four of the core itself, never the window for a
    // tool (`mimir_ui::access::WindowExecutor`).
    ("AgentInFront", "which agent sits at the terminal of a pane"),
    (
        "TalkTo",
        "text and Enter for the agent that is proven to sit there",
    ),
    ("ShellPlace", "where the shell of a pane stands"),
    ("PaneOfProcess", "in which pane a program runs"),
    ("SaveProfile", "the profiles"),
    ("SaveProfileForm", "the profiles"),
    ("DeleteProfile", "the profiles"),
    ("ImportGoProfiles", "the profiles"),
    ("CopyProductionProfiles", "the profiles"),
    ("ImportGoKnownHosts", "the known hosts"),
    ("ConfirmKnownHosts", "the known hosts"),
    ("RemoveHostKey", "the known hosts"),
    ("AnswerOtherKeys", "the keys offered to a host"),
    ("ConnectUnconfirmed", "a host the user did not confirm"),
    ("TestSshProfile", "a host, without a pane"),
    ("InstallTmux", "the programs of a host"),
    ("UploadToPane", "the files of a host"),
    ("TypeResume", "an earlier session of an agent"),
];

/// The requests of [`MAY_BE_ASKED`] that read the state of the vault, the
/// keys, the hooks or the record, or the earlier sessions of an agent and
/// which panes ran isolated. A page asks them when it is shown, so
/// they are allowed for `show_page` and for no other tool: a tool that
/// made the window read the state of the vault or the list of the keys
/// would otherwise pass as "a page polled" (finding TH-3 of the review).
/// That the window asks nothing by itself while the sweep runs is checked
/// before the first call.
const STATUS_READS: [&str; 15] = [
    "Vault",
    "VaultLocking",
    "VaultWays",
    "HardwareKey",
    "VaultHealth",
    "SecretSources",
    "KeyringEntries",
    "ListKeys",
    "ListSshKeys",
    "ListHostHooks",
    "HostHooksFile",
    "ListChecks",
    "RecordStatus",
    "AgentSessions",
    "IsolatedPaneRecords",
];

/// The one status a tool makes the window read without a page: after every
/// connect it asks how the hooks of the hosts stand (`docs/SPEC.md`, "Hooks
/// über SSH"; `src/workspace/host_hooks.rs`), for the marks in the sidebar
/// and the overview. The answer goes to the window, never to the client.
const READ_AFTER_A_CONNECT: [(&str, &str); 4] = [
    ("open_host_session", "ListHostHooks"),
    ("open_host_session", "ListChecks"),
    ("connect_profile", "ListHostHooks"),
    ("connect_profile", "ListChecks"),
];

/// The calls of the sweep the window is expected to refuse, each with the
/// code and the reason. A refusal that is not listed here fails the sweep:
/// a call the window refuses sends nothing and proves nothing, so it must
/// not count as swept unseen (finding TH-3 of the review). The other
/// calls are made so that the window can carry each out. Whoever adds one
/// says why the call cannot be made to pass instead.
const REFUSED_BY_THE_WINDOW: [(&str, RefusalCode, &str); 4] = [
    (
        "open_reference",
        RefusalCode::Invalid,
        "the gate makes a link of it and hands the window that; `open_link` is swept",
    ),
    (
        "list_agent_sessions",
        RefusalCode::Barred,
        "held back at the gate, and the window carries it out for nobody",
    ),
    (
        "resume_agent_session",
        RefusalCode::Barred,
        "held back at the gate, and the window carries it out for nobody",
    ),
    (
        "held_call",
        RefusalCode::Invalid,
        "the gate asks the core itself (`access::held`); the window has no part in it",
    ),
];

/// How a request is called: the name of its variant.
fn request_name(request: &Request) -> String {
    format!("{request:?}")
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect()
}

/// Lets the window carry out a tool and gives back its answer, if it has
/// one by now (a pane that is being opened is answered when the core
/// announces it).
fn carried_out(setup: &mut Setup, tool: Tool) -> Option<Result<Carried, Refusal>> {
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    answer.try_recv().ok()
}

/// A window that has what the calls name: pane 1 in a session of Mimir's
/// tmux and in a Git directory, pane 2 beside it, the profiles, and a
/// folder, whose id this gives.
fn with_all_a_tool_names<'a>(
    cx: &'a mut TestAppContext,
    kept: &std::path::Path,
) -> (Setup<'a>, String) {
    let mut setup = open_with_sessions(cx, &["pane-1"], false);
    setup.announce(1);
    setup.split_right(2);
    let profiles = [build_box(), staging()];
    setup.core.profiles.borrow_mut().extend(profiles);
    let store = mimir_core::store::Store::open(kept).expect("the store opens");
    let folders = mimir_ui::pane_folders::PaneFolders::new(store);
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.keep_pane_folders(folders);
            workspace.load_profiles(window, cx);
        });
    setup.cx.run_until_parked();
    let made = Tool::CreateFolder {
        name: "swept".to_owned(),
    };
    assert!(matches!(carried_out(&mut setup, made), Some(Ok(_))));
    let folder = folder_id(&mut setup, "swept");
    *setup.core.branches.borrow_mut() = vec![in_git(1, "main", None, Some("~/mimir-rs"))];
    a_branch_round(&mut setup);
    setup.core.take();
    (setup, folder)
}

/// Every tool there is, carried out by the real window with panes 1 and 2
/// and a profile it knows: none of the requests that reach the core is one
/// of [`NEVER_ASKED`], and none is a request this test does not know.
///
/// Not blind: every call is counted by how it ended. It was carried out,
/// or it waits for a pane the core has yet to announce, or it was refused
/// and stands in [`REFUSED_BY_THE_WINDOW`] with that code; any other
/// refusal fails. Each class has its floor or ceiling, and the tools did
/// reach the core (`read_pane` asked it for the pane). A request that
/// reads the state of the vault, the keys, the hooks or the record
/// ([`STATUS_READS`]) is taken from `show_page` alone, and the window is
/// seen to ask nothing by itself before the first call.
///
/// Fails if the window turns a tool into a request for the vault, a key,
/// the hooks or a right: for example with
/// `Tool::ShowSidebar {} => { drop(self.client.send(Request::LockVault {})); … }`
/// in `Workspace::carry_out` (`src/workspace/access.rs`), or with a new
/// tool that sends one (it has to be given a call in
/// `mimir-core/tests/support/tool_sweep.rs`, which panics for a tool
/// without one). A new request fails here as well until it is put into
/// one of the two lists: what a tool may cause is then a decision.
#[gpui::test]
fn no_tool_the_window_carries_out_asks_the_core_for_what_no_tool_may_reach(
    cx: &mut TestAppContext,
) {
    let kept = tempfile::tempdir().expect("a directory");
    let (mut setup, folder) = with_all_a_tool_names(cx, kept.path());
    // An address goes to this, never to the system.
    let _opened = links_opened(&mut setup);
    let names = tool_sweep::Names {
        folder,
        ..tool_sweep::Names::for_profile(&build_box().id)
    };
    assert_eq!((names.pane, names.other), (1, 2), "the panes of `open_two`");
    let mut calls = tool_sweep::realistic(&names);
    // The calls that take the pane away come behind the others, which
    // need it; the pages come last, so that no page is shown, and asks for
    // what it shows, while another tool is looked at. The session of the
    // host is ended before another call opens it: one that a pane shows is
    // reached as that pane. The group of the pane is folded before the pane
    // goes into the folder, and the folder goes last of what names it.
    calls.sort_by_key(|tool| match tool.name() {
        "end_host_session" | "fold_group" => 0,
        "remove_folder" => 2,
        "detach_pane" => 3,
        "close_pane" => 4,
        "show_page" => 5,
        _ => 1,
    });

    // The control of the status reads: left alone, the window of this
    // test asks the core for nothing. What is asked during a call is so
    // asked because of the call.
    setup.core.requests.borrow_mut().clear();
    setup.cx.run_until_parked();
    let by_itself: Vec<String> = setup
        .core
        .requests
        .borrow()
        .iter()
        .map(request_name)
        .collect();
    assert_eq!(
        by_itself,
        Vec::<String>::new(),
        "the window asks the core by itself; the sweep could not tell that from a tool"
    );

    let mut next_pane = 3;
    let (mut carried, mut pending, mut refused) = (0, 0, 0);
    let mut asked_at_all = std::collections::BTreeSet::new();
    let mut unexpected = Vec::new();
    let mut status_reads = std::collections::BTreeSet::new();
    for tool in calls {
        // The gate answers these itself: the window is never handed them.
        if matches!(
            tool.name(),
            "list_panes" | "wait_for" | "current_access" | "list_pane_rights" | "end_auto_mode"
        ) {
            continue;
        }
        setup.core.requests.borrow_mut().clear();

        let answer = carried_out(&mut setup, tool.clone());

        match &answer {
            // Answered when the core announces the pane (below).
            None => pending += 1,
            Some(Ok(_)) => carried += 1,
            Some(Err(refusal)) => {
                let expected = REFUSED_BY_THE_WINDOW
                    .iter()
                    .any(|(name, code, _)| *name == tool.name() && *code == refusal.code);
                if !expected {
                    unexpected.push(format!("{}: {refusal:?}", tool.name()));
                }
                refused += 1;
            }
        }
        // A pane the window asked for is announced, as the core does, so
        // that the next call finds the window ready; what the window
        // sends then is looked at as well.
        let opens = setup.core.requests.borrow().iter().any(|request| {
            matches!(
                request_name(request).as_str(),
                "OpenPane" | "ReopenPane" | "OpenSshPane"
            )
        });
        if opens {
            setup.announce(next_pane);
            next_pane += 1;
        }
        let sent: Vec<String> = setup
            .core
            .requests
            .borrow()
            .iter()
            .map(request_name)
            .collect();
        for name in &sent {
            if let Some((_, reaches)) = NEVER_ASKED.iter().find(|(barred, _)| barred == name) {
                panic!(
                    "{} made the window ask the core for {name}: no tool reaches {reaches}",
                    tool.name()
                );
            }
            assert!(
                MAY_BE_ASKED.contains(&name.as_str()),
                "{} made the window send {name}, which this test does not know: put it into \
                 MAY_BE_ASKED or NEVER_ASKED",
                tool.name()
            );
            let known = tool.name() == "show_page"
                || !STATUS_READS.contains(&name.as_str())
                || READ_AFTER_A_CONNECT.contains(&(tool.name(), name.as_str()));
            if !known {
                status_reads.insert(format!("{}: {name}", tool.name()));
            }
            asked_at_all.insert(format!("{}: {name}", tool.name()));
        }
    }

    assert!(
        unexpected.is_empty(),
        "the window refused these calls, so the sweep did not try them; make each a call the \
         window carries out, or list it in REFUSED_BY_THE_WINDOW with the reason: {unexpected:#?}"
    );
    assert!(
        status_reads.is_empty(),
        "these made the window read the state of the vault, the keys, the hooks or the record, \
         which only a page that is shown does: {status_reads:?}"
    );

    // Each class by itself: the sum alone would let refusals or calls
    // without an answer stand in for calls that were carried out. A call
    // waits only for a pane it opened; nearly all are carried out at once.
    // (45 calls at least, of which a handful open a pane.)
    let counted = format!("{carried} carried out, {pending} waiting for a pane, {refused} refused");
    assert!(carried >= 35, "{counted}");
    assert!(pending <= 8, "{counted}");
    assert_eq!(refused, REFUSED_BY_THE_WINDOW.len(), "{counted}");
    assert!(carried + pending + refused >= 45, "{counted}");
    assert!(
        asked_at_all.contains("read_pane: ReadPane"),
        "the tools did not reach the core: {asked_at_all:?}"
    );
}

/// The two lists are apart, and each request stands once.
///
/// Fails if a request is allowed and barred at once: the sweep would take
/// the first list it finds it in.
#[test]
fn a_request_is_allowed_or_barred_and_never_both() {
    let mut all: Vec<&str> = MAY_BE_ASKED
        .iter()
        .copied()
        .chain(NEVER_ASKED.iter().map(|(name, _)| *name))
        .collect();
    let listed = all.len();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), listed, "a request stands twice");
    // Every request there was when this was written (24 December 2026),
    // the three for the earlier sessions of an agent, the question whether a
    // process runs in an isolated pane, the form over a stored profile, and
    // the four of 29 and 30 December 2026: a proof by one hardware key for
    // another, taking it back, a master password by a key, and keeping only
    // the ways into the vault that are here; and the three about what a pane
    // runs in: opening one in a named runtime, asking what each runs in, and
    // whether this machine makes a box; and the two the gate asks for auto
    // mode: where the shell of a pane stands, and which pane a client runs in;
    // and its two for text to an agent: who sits at the terminal, and the text.
    assert_eq!(listed, 110);
    // What only a page may read is among what may be asked at all.
    for name in STATUS_READS {
        assert!(MAY_BE_ASKED.contains(&name), "{name}");
    }
}
