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
const MAY_BE_ASKED: [&str; 51] = [
    "OpenPane",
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
];

/// The requests no tool may cause, each with what it would reach.
const NEVER_ASKED: [(&str, &str); 42] = [
    ("SetUpVault", "the vault"),
    ("UnlockVault", "the vault"),
    ("LockVault", "the vault"),
    ("SetVaultAutoLock", "the vault"),
    ("StoreSecret", "the vault"),
    ("ForgetSecret", "the vault"),
    ("UnlockVaultWithKey", "the vault"),
    ("AddVaultKey", "the vault"),
    ("RemoveVaultWay", "the vault"),
    ("ChangeMasterPassword", "the vault"),
    ("AnswerForNewVaultKey", "the vault"),
    ("TakeOverVault", "the vault"),
    ("DeleteVault", "the vault"),
    ("ConfirmVaultGone", "the vault"),
    ("OpenVaultUnprotected", "the vault"),
    ("StartSealsAnew", "the seals"),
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
    ("SaveProfile", "the profiles"),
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

/// Every tool there is, carried out by the real window with panes 1 and 2
/// and a profile it knows: none of the requests that reach the core is one
/// of [`NEVER_ASKED`], and none is a request this test does not know.
///
/// Not blind: the window refuses none of the calls as an unknown pane, and
/// the tools did reach the core (`read_pane` asked it for the pane).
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
    let mut setup = with_two_profiles(cx);
    // An address goes to this, never to the system.
    let _opened = links_opened(&mut setup);
    let names = tool_sweep::Names::for_profile(&build_box().id);
    assert_eq!((names.pane, names.other), (1, 2), "the panes of `open_two`");
    let mut calls = tool_sweep::realistic(&names);
    // The calls that take the pane away come last: the others need it.
    calls.sort_by_key(|tool| match tool.name() {
        "detach_pane" => 1,
        "close_pane" => 2,
        _ => 0,
    });

    let mut next_pane = 3;
    let mut swept = 0;
    let mut asked_at_all = std::collections::BTreeSet::new();
    for tool in calls {
        // The gate answers these itself: the window is never handed them.
        if matches!(
            tool.name(),
            "list_panes" | "wait_for" | "current_access" | "list_pane_rights"
        ) {
            continue;
        }
        setup.core.requests.borrow_mut().clear();

        let answer = carried_out(&mut setup, tool.clone());

        if let Some(answer) = &answer {
            assert!(
                !refused_as_unknown(answer),
                "{}: the window does not know the pane, so the sweep did not try it",
                tool.name()
            );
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
            asked_at_all.insert(format!("{}: {name}", tool.name()));
        }
        swept += 1;
    }

    assert!(swept >= 45, "{swept} tools were carried out");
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
    // Every request there was when this was written (24 December 2026).
    assert_eq!(listed, 93);
}
