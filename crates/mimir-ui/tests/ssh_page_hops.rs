//! The jump hosts in the editor of the page "SSH" (`docs/SPEC.md`, "Ketten
//! von Jump Hosts"): adding, moving and removing them, and that what was
//! typed for one never comes to another.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{px, size, Entity, Modifiers, TestAppContext, VisualTestContext};
use mimir_proto::ssh::{HopPart, SshField, SshFieldProblem, SshJump, SshProblem, SshProfile};
use mimir_proto::SecretSlot;
use mimir_ui::ssh_page::{self, SaveRequest, SshPage, SshPageEvent};
use mimir_ui::vault_content::HoldsVaultContent;

type Saved = Rc<RefCell<Vec<SaveRequest>>>;

/// The editor of a new profile whose jump hosts are switched on.
fn open(cx: &mut TestAppContext) -> (Entity<SshPage>, &mut VisualTestContext, Saved) {
    cx.update(ssh_page::init);
    let (page, cx) = cx.add_window_view(|_, cx| SshPage::new(cx));
    // Tall enough that all of the form is in the window.
    cx.simulate_resize(size(px(1200.), px(4000.)));
    let saved = Saved::default();
    let kept = Rc::clone(&saved);
    cx.update(|_, cx| {
        cx.subscribe(&page, move |_, event: &SshPageEvent, _| {
            if let SshPageEvent::SaveRequested(request) = event {
                kept.borrow_mut().push(request.clone());
            }
        })
        .detach();
    });
    cx.update(|window, cx| page.update(cx, |page, cx| page.new_profile(window, cx)));
    cx.run_until_parked();
    click(cx, "ssh-switch-jump");
    (page, cx, saved)
}

fn shown(cx: &mut VisualTestContext, selector: &str) -> bool {
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    let bounds = cx.debug_bounds(selector);
    let bounds = bounds.unwrap_or_else(|| panic!("the page shows no {selector}"));
    cx.simulate_click(bounds.center(), Modifiers::none());
}

fn type_into(cx: &mut VisualTestContext, field: &str, text: &str) {
    click(cx, &format!("ssh-field-{field}"));
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input(text);
}

fn jumps(page: &Entity<SshPage>, cx: &mut VisualTestContext) -> Vec<SshJump> {
    page.read_with(cx, |page, cx| page.draft(cx))
        .expect("a draft")
        .jumps
}

fn hosts(page: &Entity<SshPage>, cx: &mut VisualTestContext) -> Vec<String> {
    jumps(page, cx).into_iter().map(|jump| jump.host).collect()
}

/// Two hops, each with a password typed for it.
fn two_hops(cx: &mut VisualTestContext) {
    type_into(cx, "jump-host", "one.example");
    click(cx, "ssh-jump-auth-password");
    type_into(cx, "jump-password", "made-up-one");
    click(cx, "ssh-hop-add");
    type_into(cx, "jump-host", "two.example");
    click(cx, "ssh-jump-auth-password");
    type_into(cx, "jump-password", "made-up-two");
}

/// Fails if a typed secret stayed in the fields or at its position when the
/// hops are moved (`put_hop_away`, `show_hop`, `typed_hop_secrets`).
#[gpui::test]
fn what_was_typed_for_a_hop_goes_with_it_when_it_is_moved(cx: &mut TestAppContext) {
    let (page, cx, saved) = open(cx);
    assert!(!shown(cx, "ssh-hop-1"), "one hop has no list");
    two_hops(cx);
    assert_eq!(hosts(&page, cx), ["one.example", "two.example"]);

    click(cx, "ssh-hop-up-2");
    assert_eq!(hosts(&page, cx), ["two.example", "one.example"]);
    let slots: Vec<u8> = jumps(&page, cx).iter().map(|jump| jump.slot).collect();
    assert_eq!(slots, [2, 1]);

    click(cx, "ssh-save");
    let saved = saved.borrow();
    let typed: Vec<(SecretSlot, &str)> = saved[0]
        .jump_secrets
        .iter()
        .map(|(slot, secret)| (*slot, secret.expose()))
        .collect();
    assert_eq!(
        typed,
        [
            (SecretSlot::Hop(2), "made-up-two"),
            (SecretSlot::Jump, "made-up-one"),
        ]
    );
}

/// Fails if the secret of a removed hop were still sent, or if a new hop
/// took its place among the secrets of a saved profile (`free_slot`).
#[gpui::test]
fn a_removed_hop_leaves_nothing_to_the_next_one(cx: &mut TestAppContext) {
    let (page, cx, _saved) = open(cx);
    let hop = |host: &str, slot| SshJump {
        host: host.to_owned(),
        slot,
        ..SshJump::default()
    };
    let profile = SshProfile {
        id: "p".to_owned(),
        host: "target.example".to_owned(),
        user: "dev".to_owned(),
        jumps: vec![hop("one.example", 1), hop("two.example", 2)],
        ..SshProfile::default()
    };
    cx.update(|window, cx| {
        page.update(cx, |page, cx| {
            page.set_profiles(vec![profile], Vec::new(), cx);
            page.edit_profile("p", window, cx);
        });
    });
    cx.run_until_parked();
    click(cx, "ssh-hop-remove-2");
    assert_eq!(hosts(&page, cx), ["one.example"]);
    click(cx, "ssh-hop-add");
    let slots: Vec<u8> = jumps(&page, cx).iter().map(|jump| jump.slot).collect();
    assert_eq!(slots, [1, 3], "the place of the removed hop stays empty");
}

/// Fails if a lock of the vault left what was typed for a hop that is not
/// open (`clear_secrets`).
#[gpui::test]
fn a_lock_of_the_vault_wipes_what_was_typed_for_every_hop(cx: &mut TestAppContext) {
    let (page, cx, saved) = open(cx);
    two_hops(cx);
    page.update(cx, |page, cx| {
        assert!(page.holds_vault_content(cx));
        page.vault_locked(cx);
        assert!(!page.holds_vault_content(cx));
    });
    click(cx, "ssh-hop-1");
    click(cx, "ssh-save");
    assert!(saved.borrow()[0].jump_secrets.is_empty());
}

/// Fails if a problem of a hop that is not open were not shown at all
/// (`show_hop_with_problem`), or if a sixth hop could be added.
#[gpui::test]
fn a_refused_hop_is_opened_and_there_are_at_most_five(cx: &mut TestAppContext) {
    let (page, cx, _saved) = open(cx);
    for number in 1..5 {
        type_into(cx, "jump-host", &format!("hop{number}.example"));
        click(cx, "ssh-hop-add");
    }
    type_into(cx, "jump-host", "hop5.example");
    assert!(!shown(cx, "ssh-hop-add"));

    let problem = SshFieldProblem {
        field: SshField::of_hop(2, HopPart::Host),
        problem: SshProblem::Twice,
    };
    page.update(cx, |page, cx| page.save_refused(vec![problem], cx));
    cx.run_until_parked();
    assert!(shown(cx, "ssh-problem-jump-host"));
    let open = page.read_with(cx, |page, cx| page.field_text(SshField::JumpHost, cx));
    assert_eq!(open, "hop2.example");
}

/// A hop whose fields are put away says in its row that saving forgets the
/// secret kept for it: the user has changed its host and gone on to another
/// hop, or has changed the user of the target, which a hop without one of
/// its own is reached as.
///
/// Fails if only the fields of the open hop say it (`hop_forgets`).
#[gpui::test]
fn a_hop_that_is_put_away_says_that_its_secret_would_be_forgotten(cx: &mut TestAppContext) {
    use mimir_proto::ssh::SshAuth;
    use mimir_ui::ssh_page::KeptSecret;

    let (page, cx, _saved) = open(cx);
    let hop = |host: &str, user: &str, slot| SshJump {
        host: host.to_owned(),
        user: user.to_owned(),
        auth: SshAuth::Password,
        slot,
        ..SshJump::default()
    };
    let profile = SshProfile {
        id: "p".to_owned(),
        host: "target.example".to_owned(),
        user: "dev".to_owned(),
        jumps: vec![hop("one.example", "gate", 1), hop("two.example", "", 2)],
        ..SshProfile::default()
    };
    let kept = [SecretSlot::Jump, SecretSlot::Hop(2)]
        .map(|slot| KeptSecret {
            id: "p".to_owned(),
            slot,
        })
        .to_vec();
    cx.update(|window, cx| {
        page.update(cx, |page, cx| {
            page.set_profiles(vec![profile], kept, cx);
            page.edit_profile("p", window, cx);
        });
    });
    cx.run_until_parked();
    assert!(!shown(cx, "ssh-hop-forgets-1") && !shown(cx, "ssh-hop-forgets-2"));

    // The first hop is open: its fields say it, and once the second is
    // open its row does.
    type_into(cx, "jump-host", "other.example");
    assert!(!shown(cx, "ssh-hop-forgets-1"), "said at the fields");
    click(cx, "ssh-hop-2");
    assert!(shown(cx, "ssh-hop-forgets-1"));
    click(cx, "ssh-hop-1");
    type_into(cx, "jump-host", "one.example");
    click(cx, "ssh-hop-2");
    assert!(!shown(cx, "ssh-hop-forgets-1"), "as it was");

    // The second hop has no user of its own.
    click(cx, "ssh-hop-1");
    type_into(cx, "user", "root");
    assert!(shown(cx, "ssh-hop-forgets-2"));
    assert!(!shown(cx, "ssh-hop-forgets-1"));
}
