//! The workspace: the tools that arrange the window do not reach an
//! isolated pane sideways (`docs/SPEC.md`, "Werkzeuge zum Anordnen des
//! Fensters"; finding L7 of the audit of the control interface, 24 December
//! 2026). The gate refuses a call that names an isolated pane; these are
//! the calls that name another pane, a folder or a host and would move,
//! resize, fold away or regroup an isolated one all the same.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_proto::control::PaneSide;

fn code_of(answer: Result<Carried, Refusal>) -> Result<Carried, RefusalCode> {
    answer.map_err(|refusal| refusal.code)
}

/// Fails if `resize_split_for_client` moves the border without asking
/// `reshapes_an_isolated_pane`.
#[gpui::test]
fn a_client_moves_no_border_an_isolated_pane_stands_at(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    isolate(&mut setup, 3);
    let before = setup.shares();

    // The border between panes 2 and 3, named by pane 2, which the client
    // may reach: as a border that is not there.
    let at_the_isolated = carry(
        &mut setup,
        Tool::ResizeSplit {
            pane: 2,
            side: Side::Right,
            percent: 10,
        },
    );
    let no_border = carry(
        &mut setup,
        Tool::ResizeSplit {
            pane: 2,
            side: Side::Below,
            percent: 10,
        },
    );
    assert!(at_the_isolated.is_err());
    assert_eq!(at_the_isolated, no_border);
    assert_eq!(setup.shares(), before);

    // The border between panes 1 and 2 leaves pane 3 as it is: moved.
    assert_eq!(
        carry(
            &mut setup,
            Tool::ResizeSplit {
                pane: 1,
                side: Side::Right,
                percent: 10,
            }
        ),
        Ok(Carried::Changed(Change::SplitResized { pane: 1 }))
    );
    let after = setup.shares();
    assert!(same_share(after[0][2], before[0][2]), "{after:?}");
    assert!(!same_share(after[0][0], before[0][0]), "{after:?}");
}

/// Fails if `move_pane_for_client` moves the pane without asking
/// `reshapes_an_isolated_pane`.
#[gpui::test]
fn a_client_moves_no_pane_whose_going_reshapes_an_isolated_one(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    isolate(&mut setup, 3);
    assert_eq!(setup.shape(), "[1 2 3]");

    // Pane 1 under pane 2: the row would have two places, and pane 3 half
    // of it.
    let answer = carry(
        &mut setup,
        Tool::MovePane {
            pane: 1,
            beside: 2,
            side: PaneSide::Below,
        },
    );

    assert_eq!(code_of(answer), Err(RefusalCode::Invalid));
    assert_eq!(setup.shape(), "[1 2 3]");
    // (That the same move is made where no pane is isolated is
    // `a_client_moves_a_pane_as_a_drag_of_its_header_does`.)
}

/// Fails if `carry_out` no longer asks
/// `arranges_a_folder_kept_from_clients`, or `fold_group_for_client` no
/// longer asks `folder_holds_isolated`.
#[gpui::test]
fn a_folder_that_holds_an_isolated_pane_is_not_a_clients_to_arrange(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.split_right(2);
    let folder = setup.workspace.update(setup.cx, |workspace, cx| {
        let folder = workspace
            .create_folder("mimir", Some(PaneId(1)), cx)
            .expect("made");
        workspace.put_in_folder(PaneId(2), Some(folder.clone()), cx);
        folder
    });
    // Pane 2 has the keyboard: it is isolated.
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);
    let missing = "0123456789abcdef0123456789abcdef".to_owned();

    let tools: [fn(String) -> Tool; 4] = [
        |folder: String| Tool::RemoveFolder { folder },
        |folder: String| Tool::RenameFolder {
            folder,
            name: "other".to_owned(),
        },
        |folder: String| Tool::MoveFolder { folder, up: true },
        |folder: String| Tool::FoldGroup {
            folder: Some(folder),
            host: None,
            pane: None,
            folded: true,
        },
    ];
    for tool in tools {
        let held = carry(&mut setup, tool(folder.clone()));
        let not_there = carry(&mut setup, tool(missing.clone()));
        assert!(held.is_err(), "{held:?}");
        // Word for word what a folder that is not there is answered.
        assert_eq!(held, not_there);
    }

    // The folder is as it was, with both panes and its name.
    let (folders, panes) = setup.workspace.read_with(setup.cx, |workspace, _| {
        (
            workspace.folders(),
            [PaneId(1), PaneId(2)].map(|pane| workspace.pane_folder(pane).map(str::to_owned)),
        )
    });
    assert_eq!(folders, [(folder.clone(), "mimir".to_owned())]);
    assert_eq!(panes, [Some(folder.clone()), Some(folder.clone())]);
    assert!(!group_folded(
        &mut setup,
        &mimir_ui::sidebar::Target::Folder(folder)
    ));
}

/// Fails if `host_group_told` lets a group through again as soon as one of
/// its panes is not isolated.
#[gpui::test]
fn a_group_with_an_isolated_pane_is_folded_for_no_client(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let here = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.sidebar().read(cx).overview().hosts[0]
            .host
            .clone()
    });
    // Without an isolated pane this machine folds.
    assert_eq!(
        carry(&mut setup, fold(None, Some(here.as_str()), None, true)),
        Ok(Carried::Changed(Change::GroupFolded { folded: true }))
    );
    carry(&mut setup, fold(None, Some(here.as_str()), None, false)).expect("unfolded");

    isolate(&mut setup, 2);
    let with_isolated = carry(&mut setup, fold(None, Some(here.as_str()), None, true));
    let nowhere = carry(&mut setup, fold(None, Some("nowhere"), None, true));

    assert!(with_isolated.is_err());
    assert_eq!(with_isolated, nowhere);
    assert!(!group_folded(
        &mut setup,
        &mimir_ui::sidebar::Target::Host(here)
    ));
}

/// Finding GF-L1 of the review: a pane a seal holds back until the vault
/// is open is kept from clients as an isolated one is, and the arranging
/// tools keep away from it alike. Fails if `kept_from_clients` looks at
/// the user's isolation only.
#[gpui::test]
fn a_pane_a_seal_holds_back_is_not_reshaped_either(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    // The gate says that pane 3 is held back by a seal.
    let state = mimir_ui::ai_page::AiState {
        withheld_panes: [3].into_iter().collect(),
        ..access_on()
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(state, 1_766_160_000_000, cx)
    });
    setup.cx.run_until_parked();
    let before = setup.shares();

    let answer = carry(
        &mut setup,
        Tool::ResizeSplit {
            pane: 2,
            side: Side::Right,
            percent: 10,
        },
    );

    assert_eq!(code_of(answer), Err(RefusalCode::Invalid));
    assert_eq!(setup.shares(), before);
}
