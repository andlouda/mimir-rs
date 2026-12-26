//! References to merge requests and issues.

use super::*;

// Merge requests and issues named by their number (docs/SPEC.md, "MR- und
// Issue-Verweise"): links to the address Mimir makes from the remote of the
// pane, only once the remote is known. Which text is one is tested without
// a window in `crates/mimir-term/tests/references.rs`.

const GITLAB: &str = "https://gitlab.example.org/group/project";
const GITHUB: &str = "https://github.com/owner/repo";
const GITLAB_MR: &str = "https://gitlab.example.org/group/project/-/merge_requests/243";
const GITLAB_ISSUE: &str = "https://gitlab.example.org/group/project/-/issues/17";
const GITHUB_ISSUE: &str = "https://github.com/owner/repo/issues/17";

/// `!243` in the columns 4 to 7 of row 0, `#17` in the columns 13 to 15.
const REFERENCES: &str = "see !243 and #17 now";

fn tell_remote(view: &Entity<TerminalView>, cx: &mut VisualTestContext, remote: Option<&str>) {
    view.update(cx, |view, cx| {
        view.set_remote(remote.map(str::to_owned), cx)
    });
    cx.run_until_parked();
}

/// How often the pane asked its owner for the remote.
fn remote_wanted(events: &Events) -> usize {
    events
        .borrow()
        .iter()
        .filter(|event| **event == TerminalViewEvent::RemoteWanted)
        .count()
}

#[gpui::test]
fn ctrl_and_a_click_on_a_reference_opens_the_address_made_from_a_gitlab_remote(
    cx: &mut TestAppContext,
) {
    let (view, cx, events, geometry) = open(cx, 40, REFERENCES);
    tell_remote(&view, cx, Some(GITLAB));

    // Underlined like an address, and the line at the foot shows where it
    // leads before anything is opened.
    point_at(cx, geometry.cell_center(0, 5), Modifiers::control());
    assert_eq!(underlined(cx, geometry), [(0, 4, 8)]);
    assert_eq!(
        target_shown(&view, cx),
        Some(LinkTarget {
            target: GITLAB_MR.to_owned(),
            words_differ: false,
        })
    );
    assert!(cx.debug_bounds("terminal-link-target").is_some());
    assert!(cx.debug_bounds("terminal-link-target-differs").is_none());
    assert_eq!(chosen(&events), Vec::<String>::new());

    cx.simulate_click(geometry.cell_center(0, 5), Modifiers::control());
    assert_eq!(chosen(&events), [GITLAB_MR]);

    point_at(cx, geometry.cell_center(0, 15), Modifiers::control());
    assert_eq!(underlined(cx, geometry), [(0, 13, 16)]);
    assert_eq!(
        target_shown(&view, cx).map(|shown| shown.target),
        Some(GITLAB_ISSUE.to_owned())
    );
    cx.simulate_click(geometry.cell_center(0, 13), Modifiers::control());
    assert_eq!(chosen(&events), [GITLAB_MR, GITLAB_ISSUE]);

    // Beside them, and without Ctrl, nothing is chosen.
    cx.simulate_click(geometry.cell_center(0, 9), Modifiers::control());
    cx.simulate_click(geometry.cell_center(0, 5), Modifiers::none());
    assert_eq!(chosen(&events), [GITLAB_MR, GITLAB_ISSUE]);
}

#[gpui::test]
fn with_a_github_remote_an_issue_leads_to_its_page_and_a_merge_request_is_no_link(
    cx: &mut TestAppContext,
) {
    let (view, cx, events, geometry) = open(cx, 40, REFERENCES);
    tell_remote(&view, cx, Some(GITHUB));

    point_at(cx, geometry.cell_center(0, 14), Modifiers::control());
    assert_eq!(underlined(cx, geometry), [(0, 13, 16)]);
    assert_eq!(
        target_shown(&view, cx).map(|shown| shown.target),
        Some(GITHUB_ISSUE.to_owned())
    );
    cx.simulate_click(geometry.cell_center(0, 14), Modifiers::control());
    assert_eq!(chosen(&events), [GITHUB_ISSUE]);

    // GitHub has no merge requests.
    point_at(cx, geometry.cell_center(0, 5), Modifiers::control());
    assert_eq!(underlined(cx, geometry), []);
    assert_eq!(target_shown(&view, cx), None);
    cx.simulate_click(geometry.cell_center(0, 5), Modifiers::control());
    assert_eq!(chosen(&events), [GITHUB_ISSUE]);
}

#[gpui::test]
fn without_a_known_remote_a_reference_is_text(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, 40, REFERENCES);

    for remote in [None, Some("https://git.example.org/group/project")] {
        tell_remote(&view, cx, remote);
        for column in [5, 14] {
            point_at(cx, geometry.cell_center(0, column), Modifiers::control());
            assert_eq!(underlined(cx, geometry), [], "{remote:?} {column}");
            assert_eq!(target_shown(&view, cx), None);
            assert!(cx.debug_bounds("terminal-link-target-line").is_none());
            cx.simulate_click(geometry.cell_center(0, column), Modifiers::control());
            right_click(cx, geometry.cell_center(0, column));
            assert!(cx.debug_bounds("menu-copy-address").is_none());
            cx.simulate_keystrokes("escape");
        }
    }
    assert_eq!(chosen(&events), Vec::<String>::new());
}

#[gpui::test]
fn the_menu_opened_over_a_reference_copies_the_full_address(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, 40, REFERENCES);
    tell_remote(&view, cx, Some(GITLAB));
    cx.write_to_clipboard(ClipboardItem::new_string("other".into()));

    right_click(cx, geometry.cell_center(0, 6));
    click_entry(cx, "menu-copy-address");

    assert_eq!(clipboard(cx).as_deref(), Some(GITLAB_MR));
    assert!(cx.debug_bounds("context-menu").is_none(), "the menu closed");
    assert_eq!(chosen(&events), Vec::<String>::new());
}

#[gpui::test]
fn the_pane_asks_for_the_remote_when_ctrl_goes_down_and_not_again_while_it_is_fresh(
    cx: &mut TestAppContext,
) {
    let (view, cx, events, geometry) = open(cx, 40, REFERENCES);
    // A pane whose owner does not tell the remote never asks.
    point_at(cx, geometry.cell_center(0, 5), Modifiers::control());
    point_at(cx, geometry.cell_center(0, 5), Modifiers::none());
    assert_eq!(remote_wanted(&events), 0);

    view.update(cx, |view, _| view.watch_remote());
    // Moving without Ctrl asks nothing.
    point_at(cx, geometry.cell_center(0, 6), Modifiers::none());
    assert_eq!(remote_wanted(&events), 0);
    // Ctrl over the pane asks, once while the question is on its way.
    cx.simulate_modifiers_change(Modifiers::control());
    assert_eq!(remote_wanted(&events), 1);
    cx.simulate_modifiers_change(Modifiers::none());
    cx.simulate_modifiers_change(Modifiers::control());
    assert_eq!(remote_wanted(&events), 1);
    assert_eq!(underlined(cx, geometry), []);

    // The answer comes while Ctrl is held: the reference under the pointer
    // is underlined without another move.
    tell_remote(&view, cx, Some(GITLAB));
    assert_eq!(underlined(cx, geometry), [(0, 4, 8)]);

    // A fresh answer is not asked for again, by Ctrl or by the menu.
    cx.simulate_modifiers_change(Modifiers::none());
    cx.simulate_modifiers_change(Modifiers::control());
    cx.simulate_modifiers_change(Modifiers::none());
    right_click(cx, geometry.cell_center(0, 10));
    cx.simulate_keystrokes("escape");
    assert_eq!(remote_wanted(&events), 1);
    // Asking opens nothing.
    assert_eq!(chosen(&events), Vec::<String>::new());
}

/// Found by acceptance test 6: Ctrl went down once where there is no remote,
/// the shell went into a project, and from then on a click on `!243` with
/// Ctrl opened nothing, however often: the pane had not seen the key come
/// up (a window without the keyboard is not told) and never asked again.
#[gpui::test]
fn a_click_with_ctrl_on_a_reference_asks_anew_once_a_line_was_sent_off(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, 40, REFERENCES);
    view.update(cx, |view, _| view.watch_remote());
    let on_it = geometry.cell_center(0, 5);
    point_at(cx, on_it, Modifiers::control());
    tell_remote(&view, cx, None);
    assert_eq!(remote_wanted(&events), 1);
    // The answer is fresh: a click asks nothing.
    cx.simulate_click(on_it, Modifiers::control());
    assert_eq!(remote_wanted(&events), 1);

    // `cd project` and Enter. The next click asks, once.
    cx.simulate_keystrokes("enter");
    cx.simulate_click(on_it, Modifiers::control());
    cx.simulate_click(on_it, Modifiers::control());
    assert_eq!(remote_wanted(&events), 2);
    tell_remote(&view, cx, Some(GITLAB));
    cx.simulate_click(on_it, Modifiers::control());
    assert_eq!(chosen(&events), [GITLAB_MR]);
    assert_eq!(remote_wanted(&events), 2);

    // Beside a reference, and without Ctrl, a click is no occasion.
    cx.simulate_keystrokes("enter");
    cx.simulate_click(geometry.cell_center(0, 1), Modifiers::control());
    cx.simulate_click(geometry.cell_center(0, 14), Modifiers::none());
    assert_eq!(remote_wanted(&events), 2);
}

/// An answer to a question from before Enter says where the pane was then.
#[gpui::test]
fn an_answer_that_was_on_its_way_at_enter_is_shown_and_not_fresh(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, 40, REFERENCES);
    view.update(cx, |view, _| view.watch_remote());
    cx.simulate_modifiers_change(Modifiers::none());
    point_at(cx, geometry.cell_center(0, 5), Modifiers::control());
    assert_eq!(remote_wanted(&events), 1);
    cx.simulate_keystrokes("enter");
    tell_remote(&view, cx, None);
    cx.simulate_click(geometry.cell_center(0, 5), Modifiers::control());
    assert_eq!(remote_wanted(&events), 2);
    // The answer to that one is fresh again.
    tell_remote(&view, cx, None);
    cx.simulate_click(geometry.cell_center(0, 5), Modifiers::control());
    assert_eq!(remote_wanted(&events), 2);
}

#[gpui::test]
fn the_menu_over_a_reference_offers_its_address_once_the_remote_is_there(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx, 40, REFERENCES);
    view.update(cx, |view, _| view.watch_remote());

    right_click(cx, geometry.cell_center(0, 14));
    assert_eq!(remote_wanted(&events), 1);
    assert!(cx.debug_bounds("context-menu").is_some());
    assert!(cx.debug_bounds("menu-copy-address").is_none());

    // The answer arrives while the menu is open.
    tell_remote(&view, cx, Some(GITLAB));
    click_entry(cx, "menu-copy-address");
    assert_eq!(clipboard(cx).as_deref(), Some(GITLAB_ISSUE));
}

#[gpui::test]
fn a_reference_in_linked_words_or_in_an_address_follows_the_link_and_not_the_remote(
    cx: &mut TestAppContext,
) {
    // The words "MR !222" lead to their own target; `#17` in an address is
    // part of the address.
    let output = format!("{}\r\nhttps://example.org/(#17)", merge_request());
    let (view, cx, events, geometry) = open(cx, 40, &output);
    tell_remote(&view, cx, Some(GITLAB));

    cx.simulate_click(geometry.cell_center(0, 8), Modifiers::control());
    cx.simulate_click(geometry.cell_center(1, 22), Modifiers::control());
    assert_eq!(chosen(&events), [MR, "https://example.org/(#17)"]);
}
