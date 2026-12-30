//! Auto mode of a pane (`docs/SPEC.md`, "Automodus eines Panes"): what it
//! lets through unasked, what the hard list keeps asked, who can switch it
//! on, and what ends it.

use mimir_core::access::{
    AccessSettings, DeveloperMode, PaneSite, UserChange, AUTO_INHERITED, AUTO_OFF, AUTO_ON,
    PANE_AUTO,
};
use mimir_proto::control::{Levels, ServerMessage, Tool};

#[path = "support/swept_gate.rs"]
mod swept_gate;

use swept_gate::{swept, Swept};

const PANE: u64 = 1;
/// The pane the window of the tests opens for every call that opens one.
const OPENED: u64 = 9;

fn questions(swept: &Swept) -> usize {
    swept.window.asked.lock().unwrap().len()
}

async fn run_in(swept: &Swept, pane: u64, command: &str) -> ServerMessage {
    let tool = Tool::RunCommand {
        pane,
        command: command.to_owned(),
    };
    swept.call(tool).await
}

async fn run(swept: &Swept, command: &str) -> ServerMessage {
    run_in(swept, PANE, command).await
}

fn words(swept: &Swept) -> Vec<&'static str> {
    let log = swept.log.0.lock().unwrap();
    log.iter().map(|entry| entry.tool).collect()
}

/// Puts the pane of the tests into auto mode, as the user's yes would.
fn auto(swept: &Swept) {
    assert!(swept
        .gate
        .set_auto_mode_unticketed(PANE, PaneSite::Local, true));
}

/// The production change this fails for: auto mode asking about what it is
/// for, or its entries not naming it.
#[tokio::test]
async fn in_auto_mode_chains_other_machines_and_rm_below_run_unasked() {
    let swept = swept();
    auto(&swept);
    for command in [
        "ls",
        "cargo build && cargo test",
        "curl -sS https://example.org/x -o /dev/null",
        "ssh build@host uptime",
        "rm -rf build target",
        "rm notes.txt",
    ] {
        let answer = run(&swept, command).await;
        assert!(matches!(answer, ServerMessage::Done { .. }), "{command}: {answer:?}");
        assert_eq!(questions(&swept), 0, "{command}");
    }
    let log = swept.log.0.lock().unwrap();
    assert!(log
        .iter()
        .any(|entry| entry.allowed_by.as_deref() == Some(PANE_AUTO)));
}

/// The production change this fails for: anything of the hard list running
/// unasked in a pane in auto mode, once or the second time.
#[tokio::test]
async fn in_auto_mode_the_hard_list_asks_every_time() {
    let swept = swept();
    auto(&swept);
    for command in [
        "rm -rf /",
        "rm -rf ~",
        "rm -rf $HOME",
        "rm -rf *",
        "rm -rf ../x",
        "cd / && rm -rf etc",
        "sh -c 'rm -rf build'",
        "sudo apt upgrade",
        "mkfs.ext4 /dev/sda1",
        "find . -delete",
        "tmux send-keys -t 3 ls Enter",
        "$CMD --all",
    ] {
        for time in ["first", "second"] {
            let before = questions(&swept);
            let answer = run(&swept, command).await;
            assert_eq!(questions(&swept), before + 1, "{command}, {time}: {answer:?}");
        }
    }
}

/// The production change this fails for: SSH files being let through by
/// auto mode instead of refused.
#[tokio::test]
async fn in_auto_mode_ssh_files_are_refused() {
    let swept = swept();
    auto(&swept);
    let answer = run(&swept, "cat ~/.ssh/id_ed25519").await;
    assert!(matches!(answer, ServerMessage::Refused { .. }), "{answer:?}");
    assert_eq!(questions(&swept), 0);
}

/// The production change this fails for: the plain way in switching auto
/// mode on without the user's confirmed ticket.
#[test]
fn without_a_confirmed_ticket_auto_mode_does_not_go_on() {
    let swept = swept();
    assert!(!swept.gate.set_auto_mode(PANE, PaneSite::Local, true));
    assert!(!swept.gate.auto_mode(PANE));
    let begun = swept.gate.begin(UserChange::AutoMode {
        pane: PANE,
        site: PaneSite::Local,
        on: true,
    });
    assert!(!swept.gate.finish(begun));
    assert!(swept.gate.auto_mode_panes().is_empty());
    assert!(!words(&swept).contains(&AUTO_ON));
}

/// The production change this fails for: auto mode raising a level.
#[tokio::test]
async fn auto_mode_raises_no_level() {
    let swept = swept();
    auto(&swept);
    swept.gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: false,
        },
    });
    let answer = run(&swept, "ls").await;
    assert!(matches!(answer, ServerMessage::Refused { .. }), "{answer:?}");
    assert!(swept.window.carried.lock().unwrap().is_empty());
}

/// The production change this fails for: an isolated pane keeping auto
/// mode, or getting it.
#[tokio::test]
async fn isolating_ends_auto_mode_and_an_isolated_pane_gets_none() {
    let swept = swept();
    auto(&swept);
    swept.gate.set_isolated(PANE, true);
    assert!(!swept.gate.auto_mode(PANE));
    assert!(words(&swept).contains(&AUTO_OFF));
    assert!(!swept
        .gate
        .set_auto_mode_unticketed(PANE, PaneSite::Local, true));
    // Let go again, it does not come back by itself.
    swept.gate.set_isolated_unticketed(PANE, false);
    assert!(!swept.gate.auto_mode(PANE));
    let before = questions(&swept);
    run(&swept, "cargo build && cargo test").await;
    assert_eq!(questions(&swept), before + 1);
}

/// The production change this fails for: switching off not holding at once,
/// or not being logged.
#[tokio::test]
async fn switching_off_holds_at_once_and_is_logged() {
    let swept = swept();
    auto(&swept);
    assert!(!swept.gate.set_auto_mode(PANE, PaneSite::Local, false));
    assert!(!swept.gate.auto_mode(PANE));
    assert_eq!(words(&swept).iter().filter(|word| **word == AUTO_OFF).count(), 1);
    let before = questions(&swept);
    run(&swept, "cargo build && cargo test").await;
    assert_eq!(questions(&swept), before + 1);
}

/// The production change this fails for: a pane on a host having auto mode
/// without the developer mode's switch SSH, or keeping it when that goes.
#[test]
fn on_a_host_auto_mode_needs_the_switch_ssh_and_ends_with_it() {
    let swept = swept();
    assert!(!swept
        .gate
        .set_auto_mode_unticketed(PANE, PaneSite::Ssh, true));
    let free = DeveloperMode {
        on: true,
        ssh: true,
        off_at_start: true,
    };
    swept.gate.set_developer_unticketed(free);
    assert!(swept
        .gate
        .set_auto_mode_unticketed(PANE, PaneSite::Ssh, true));
    swept.gate.set_developer_unticketed(DeveloperMode {
        ssh: false,
        ..free
    });
    assert!(!swept.gate.auto_mode(PANE));
    swept.gate.set_developer_unticketed(free);
    assert!(!swept.gate.auto_mode(PANE), "it does not come back with the mode");
}

/// The production change this fails for: a pane that was closed keeping
/// auto mode for a pane that comes later.
#[test]
fn closing_the_pane_ends_auto_mode() {
    let swept = swept();
    auto(&swept);
    swept.gate.forget_pane(PANE);
    assert!(swept.gate.auto_mode_panes().is_empty());
    assert!(words(&swept).contains(&AUTO_OFF));
}

/// The production change this fails for: a new gate (a restart, another
/// window) finding auto mode that an earlier one had.
#[test]
fn auto_mode_is_in_no_store_and_a_new_run_has_none() {
    let first = swept();
    auto(&first);
    let second = swept();
    assert!(second.gate.auto_mode_panes().is_empty());
    // And nothing was written that could bring it back.
    assert!(!first.gate.simple_commands_unasked(PANE));
}

/// The production change this fails for: a pane a client opens beside a
/// local pane in auto mode not taking it over, taking it over without its
/// entry, or one opened beside any other pane taking it over.
#[tokio::test]
async fn a_pane_opened_beside_a_local_pane_in_auto_mode_takes_it_over() {
    let swept = swept();
    auto(&swept);
    let opened = swept
        .call(Tool::OpenPane {
            beside: Some(PANE),
            side: None,
            name: None,
        })
        .await;
    assert!(matches!(opened, ServerMessage::Opened { .. }), "{opened:?}");
    let births = swept.gate.auto_births();
    assert_eq!(births.inherit, vec![OPENED]);
    assert!(births.offer.is_empty());
    // Not before the window says "now".
    assert!(!swept.gate.auto_mode(OPENED));
    assert!(swept.gate.inherit_auto_mode(OPENED));
    assert!(swept.gate.auto_mode(OPENED));
    let log = swept.log.0.lock().unwrap();
    let entry = log
        .iter()
        .find(|entry| entry.tool == AUTO_INHERITED)
        .expect("the entry");
    assert_eq!(entry.pane, Some(OPENED));
    assert_eq!(entry.allowed_by.as_deref(), Some("from_pane:1"));
}

/// The production change this fails for: any call making the gate put a
/// pane into auto mode that the gate did not record as opened beside one.
#[tokio::test]
async fn nothing_is_taken_over_by_a_pane_the_gate_did_not_see_born_so() {
    let swept = swept();
    auto(&swept);
    // A pane that was there: the window's word alone gives nothing.
    assert!(!swept.gate.inherit_auto_mode(2));
    // Opened without a pane beside it: offered, not inherited.
    swept
        .call(Tool::OpenPane {
            beside: None,
            side: None,
            name: None,
        })
        .await;
    let births = swept.gate.auto_births();
    assert!(births.inherit.is_empty());
    assert_eq!(births.offer, vec![OPENED]);
    assert!(!swept.gate.inherit_auto_mode(OPENED));
    assert!(!swept.gate.auto_mode(OPENED));
    swept.gate.auto_offer_settled(OPENED);
    assert!(swept.gate.auto_births().offer.is_empty());
}

/// The production change this fails for: the pane it comes from having
/// ended its auto mode, and the new one taking it over all the same.
#[tokio::test]
async fn nothing_is_taken_over_once_the_pane_it_comes_from_is_out_of_auto_mode() {
    let swept = swept();
    auto(&swept);
    swept
        .call(Tool::OpenPane {
            beside: Some(PANE),
            side: None,
            name: None,
        })
        .await;
    swept.gate.set_auto_mode(PANE, PaneSite::Local, false);
    assert!(!swept.gate.inherit_auto_mode(OPENED));
    assert!(!swept.gate.auto_mode(OPENED));
}

/// The production change this fails for: `current_access` not naming the
/// panes in auto mode, or naming an isolated one.
#[tokio::test]
async fn current_access_names_the_panes_in_auto_mode() {
    let swept = swept();
    let ServerMessage::Access { auto_mode, .. } = swept.call(Tool::CurrentAccess {}).await
    else {
        panic!("no access");
    };
    assert!(auto_mode.is_empty());
    auto(&swept);
    let ServerMessage::Access { auto_mode, .. } = swept.call(Tool::CurrentAccess {}).await
    else {
        panic!("no access");
    };
    assert_eq!(auto_mode, vec![PANE]);
    swept.gate.set_isolated(PANE, true);
    let ServerMessage::Access { auto_mode, .. } = swept.call(Tool::CurrentAccess {}).await
    else {
        panic!("no access");
    };
    assert!(auto_mode.is_empty());
}
