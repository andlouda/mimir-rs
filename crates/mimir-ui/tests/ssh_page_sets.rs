//! The user's own sets of approvals in the form of an SSH profile
//! (`docs/SPEC.md`, "Freigabe-Sets"): the profile names them, at most as many
//! as a pane can have on, and only ones that count.

use gpui::{px, size, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext};
use mimir_core::access::ListedSet;
use mimir_core::sets::{review, ApprovalSet, SetValue, MAX_PANE_SETS, REVIEW};
use mimir_proto::ssh::{SshProfile, SshPurpose};
use mimir_ui::ssh_page::{self, Offered, SshPage};

fn id(number: usize) -> String {
    format!("{number:032x}")
}

fn own(number: usize, counts: bool) -> ListedSet {
    ListedSet {
        set: ApprovalSet {
            id: id(number),
            set: SetValue::named(&format!("Set {number}")).expect("a name"),
        },
        counts,
    }
}

fn bounds_if_any(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let middle = bounds_if_any(cx, selector)
        .unwrap_or_else(|| panic!("the page shows no {selector}"))
        .center();
    cx.simulate_click(middle, Modifiers::none());
}

fn named(page: &Entity<SshPage>, cx: &mut VisualTestContext) -> Vec<String> {
    page.read_with(cx, |page, cx| page.draft(cx))
        .expect("the editor is open")
        .approval_sets
}

fn open(
    cx: &mut TestAppContext,
    sets: Vec<ListedSet>,
    names: Vec<String>,
) -> (Entity<SshPage>, &mut VisualTestContext) {
    cx.update(ssh_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| SshPage::new(cx));
    cx.simulate_resize(size(px(1600.), px(6000.)));
    let profile = SshProfile {
        id: "p-vm".into(),
        name: "vm".into(),
        host: "10.0.0.5".into(),
        user: "dev".into(),
        purpose: Some(SshPurpose::AgentHost),
        approval_sets: names,
        ..SshProfile::default()
    };
    cx.update(|window, cx| {
        page.update(cx, |page, cx| {
            page.set_profiles(vec![profile], Vec::new(), cx);
            let offered = Offered {
                sets,
                ..Offered::default()
            };
            page.set_offered(offered, cx);
            page.edit_profile("p-vm", window, cx);
        })
    });
    cx.run_until_parked();
    (page, cx)
}

/// Fails if the form names a set that does not count, or lists the one of
/// Mimir twice.
#[gpui::test]
fn a_profile_names_the_users_own_sets_that_count(cx: &mut TestAppContext) {
    let shipped = ListedSet {
        set: review(),
        counts: true,
    };
    let (page, cx) = open(cx, vec![shipped, own(1, true), own(2, false)], Vec::new());
    assert!(bounds_if_any(cx, "ssh-own-set-1").is_none());
    click(cx, "ssh-own-set-0");
    assert_eq!(named(&page, cx), [id(1)]);
    // Beside the one of Mimir, whose switch leaves it alone.
    click(cx, "ssh-switch-review-set");
    assert_eq!(named(&page, cx), [id(1), REVIEW.to_owned()]);
    click(cx, "ssh-own-set-0");
    assert_eq!(named(&page, cx), [REVIEW.to_owned()]);
}

/// Fails if a set that no longer counts vanishes from the form while the
/// profile still names it, or cannot be taken off.
#[gpui::test]
fn a_named_set_that_does_not_count_is_said_and_can_be_taken_off(cx: &mut TestAppContext) {
    let (page, cx) = open(cx, vec![own(2, false)], vec![id(2), id(3)]);
    for row in ["ssh-own-set-0-idle", "ssh-own-set-1-idle"] {
        assert!(bounds_if_any(cx, row).is_some(), "{row}");
    }
    click(cx, "ssh-own-set-0");
    assert_eq!(named(&page, cx), [id(3)]);
}

/// Fails if the form names more sets than a pane can have on: the core
/// would cut the list without a word. That holds for the switch of Mimir's
/// own set as well, which had no limit (review of 25 December 2026): fails
/// without the question in `Switch::ReviewSet`.
#[gpui::test]
fn no_more_sets_are_named_than_a_pane_can_have_on(cx: &mut TestAppContext) {
    let sets = (1..=MAX_PANE_SETS + 1).map(|at| own(at, true)).collect();
    let (page, cx) = open(cx, sets, (1..=MAX_PANE_SETS).map(id).collect());
    click(cx, &format!("ssh-own-set-{MAX_PANE_SETS}"));
    assert_eq!(named(&page, cx).len(), MAX_PANE_SETS);
    click(cx, "ssh-switch-review-set");
    let full: Vec<String> = (1..=MAX_PANE_SETS).map(id).collect();
    assert_eq!(named(&page, cx), full, "nor the one of Mimir");
    // With room for one it goes on, and off again.
    click(cx, "ssh-own-set-0");
    click(cx, "ssh-switch-review-set");
    assert!(named(&page, cx).contains(&REVIEW.to_owned()));
    click(cx, "ssh-switch-review-set");
    assert_eq!(named(&page, cx).len(), MAX_PANE_SETS - 1);
}
