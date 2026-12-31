//! What the user's one switch takes back when it ends, what a no does to a
//! text that is on its way, and that a pane a client opens is an open one
//! without a question of its own (`docs/SPEC.md`, "Der eine Schalter";
//! findings H1, M3 and M4 of the review of `w-open`).

use std::sync::atomic::Ordering;
use std::sync::Arc;

use mimir_core::access::{
    AccessSettings, AnswerWay, Gate, PaneSite, Ticket, UserChange, Widening, OPEN_OFF,
    OPEN_SWITCH_OWED_KIND, WIDENING_REST_MS,
};
use mimir_core::limits::MachineItem;
use mimir_core::seal::Seals;
use mimir_proto::control::{Level, Levels, ReadWhat, RefusalCode, ServerMessage, Tool};

#[path = "support/swept_gate.rs"]
mod swept_gate;
#[path = "support/talking.rs"]
mod talk;

use swept_gate::{swept, swept_with, Swept};
use talk::*;

/// The pane the window of the tests opens for every call that opens one.
const OPENED: u64 = 9;
/// The connection of the client that opens panes.
const CLIENT: u64 = 7;
/// The id of a client on the page "AI"; none is made under it.
const A_CLIENT: &str = "0123456789abcdef0123456789abcdef";

fn all_levels() -> Levels {
    Levels {
        read: true,
        navigate: true,
        write: true,
        run: true,
    }
}

/// The user says yes to the bar of the switch, as the window asks it: what
/// is off by the gate's own word, and the switch last.
fn says_yes(swept: &Swept, ticket: u64) {
    let now = swept.gate.settings();
    let mut list = Vec::new();
    if !now.enabled {
        list.push(Widening::AccessOn);
    }
    let off = Level::ALL.into_iter();
    let off = off.filter(|level| !now.levels.allows(*level));
    list.extend(off.map(Widening::LevelOn));
    list.push(Widening::Open);
    assert!(swept.gate.ask_to_widen_all(Ticket(ticket), list));
    swept.now.fetch_add(WIDENING_REST_MS, Ordering::SeqCst);
    let yes = swept
        .gate
        .confirm_widenings(Ticket(ticket), AnswerWay::Click);
    assert!(yes.is_ok(), "{yes:?}");
}

/// Access and then the levels, each on its own way, as the window passes
/// them on.
fn access_goes_on(swept: &Swept) -> bool {
    let now = swept.gate.settings();
    let on = AccessSettings {
        enabled: true,
        ..now
    };
    swept.gate.set_settings_ticketed(on, swept.gate.clicked())
}

fn levels_go_on(swept: &Swept) -> bool {
    let on = AccessSettings {
        levels: all_levels(),
        ..swept.gate.settings()
    };
    swept.gate.set_settings_ticketed(on, swept.gate.clicked())
}

fn the_switch_goes_on(swept: &Swept) -> bool {
    let on = UserChange::Open { on: true };
    match swept.gate.begin_ticketed(on, swept.gate.clicked()) {
        Some(begun) => swept.gate.finish(begun),
        None => false,
    }
}

/// The whole of the one yes.
fn ai_may_work(swept: &Swept, ticket: u64) {
    says_yes(swept, ticket);
    assert!(access_goes_on(swept));
    assert!(levels_go_on(swept));
    assert!(the_switch_goes_on(swept));
    assert!(swept.gate.open_mode());
    assert_eq!(
        swept.gate.settings(),
        AccessSettings {
            enabled: true,
            levels: all_levels(),
        }
    );
    assert!(swept.gate.open_takes(PANE, PaneSite::Local));
}

fn read_pane() -> Tool {
    Tool::ReadPane {
        pane: PANE,
        what: ReadWhat::Screen,
        lines: None,
        since: None,
    }
}

async fn refused(swept: &Swept, tool: Tool) -> Option<RefusalCode> {
    match swept.call(tool).await {
        ServerMessage::Refused { code, .. } => Some(code),
        _ => None,
    }
}

/// Finding M4: "off" left access and all four levels on, so clients went on
/// reading every open pane without a question. The production change this
/// fails for: any end of the switch that leaves something the yes gave.
#[tokio::test]
async fn every_end_of_the_switch_takes_back_access_and_the_levels_it_gave() {
    for how in ["off", "all off", "vault", "access", "the run"] {
        // As a run begins: access off, reading and navigating on.
        let swept = swept_with(AccessSettings::default());
        ai_may_work(&swept, 1);
        assert_eq!(refused(&swept, read_pane()).await, None, "{how}");
        match how {
            "off" => {
                swept.gate.set_open(false);
            }
            "all off" => {
                let begun = swept.gate.begin(UserChange::AutoModeAllOff);
                swept.gate.finish(begun);
            }
            "vault" => swept.gate.vault_was_locked(),
            "access" => swept.gate.set_settings(AccessSettings {
                enabled: false,
                ..swept.gate.settings()
            }),
            _ => swept.gate.end_auto_with_the_run(),
        }
        assert!(!swept.gate.open_mode(), "{how}");
        assert_eq!(swept.gate.settings(), AccessSettings::default(), "{how}");
        for tool in [read_pane(), text(PANE, "x"), enter(PANE)] {
            let before = carried(&swept);
            assert!(refused(&swept, tool).await.is_some(), "{how}");
            assert_eq!(carried(&swept), before, "{how}");
        }
        // And it can be given again, whole.
        ai_may_work(&swept, 2);
    }
}

/// The production change this fails for: the end of the switch taking what
/// the user had switched on before it.
#[tokio::test]
async fn what_the_user_had_on_before_stays() {
    let before = AccessSettings {
        enabled: true,
        levels: Levels::default(),
    };
    let swept = swept_with(before);
    ai_may_work(&swept, 1);
    swept.gate.set_open(false);
    assert_eq!(swept.gate.settings(), before);
    assert_eq!(refused(&swept, read_pane()).await, None);
    // Levels 3 and 4 were off, and are again.
    assert!(refused(&swept, text(PANE, "x")).await.is_some());
    assert!(refused(&swept, enter(PANE)).await.is_some());
}

/// The production change this fails for: a level the user had switched off
/// for the machine coming back with the next start, because the one yes gave
/// it back there.
#[test]
fn a_level_that_was_off_for_the_machine_is_off_for_it_again() {
    let swept = swept_with(AccessSettings::default());
    let navigate = MachineItem::Level(Level::Navigate);
    swept.gate.take_on_machine(&[navigate]);
    assert!(swept.gate.machine_in_force().is_taken(navigate));
    ai_may_work(&swept, 1);
    assert!(!swept.gate.machine_in_force().is_taken(navigate));
    swept.gate.set_open(false);
    assert!(swept.gate.machine_in_force().is_taken(navigate));
    assert!(!swept.gate.settings().levels.navigate);
    // The others were off for this run alone.
    let run = MachineItem::Level(Level::Run);
    assert!(!swept.gate.machine_in_force().is_taken(run));
}

/// The levels the entry of the debt names on the disk, read from its files:
/// a mark of a deletion has no value and names none.
fn owed_on_disk(swept: &Swept) -> Vec<u64> {
    let Ok(files) = std::fs::read_dir(swept.store.directory().join(OPEN_SWITCH_OWED_KIND)) else {
        return Vec::new();
    };
    let mut owed = Vec::new();
    for file in files {
        let bytes = std::fs::read(file.expect("a file").path()).expect("it reads");
        let entry: serde_json::Value = serde_json::from_slice(&bytes).expect("an entry");
        let levels = entry["value"]["levels"].as_array();
        owed.extend(
            levels
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_u64),
        );
    }
    owed
}

/// The gate of a run that begins over what the last one left: the same
/// store and the same vault, and nothing of its memory.
fn next_run(swept: &Swept) -> Gate {
    let gate = Gate::with_clock(swept.window.clone(), swept.log.clone(), || 2_000_000);
    gate.set_settings_unticketed(AccessSettings::default());
    gate.use_seals(Seals::new(swept.place.clone()));
    gate.use_store(swept.store.clone(), swept.directory.path().to_owned());
    gate
}

/// Finding L4 of the review of `d5067bfd..52146341`: the yes gave the level
/// back in the register at once, and that it is to be taken again stood in
/// memory alone. The production change this fails for: a run that ends
/// without a word while the switch is on leaving a level on for the machine
/// that the user had switched off there; the debt being written only after
/// the register gave the level back; or staying written once it is paid.
#[test]
fn a_level_that_was_off_for_the_machine_is_off_again_after_a_run_that_ended_without_a_word() {
    let swept = swept_with(AccessSettings::default());
    let navigate = MachineItem::Level(Level::Navigate);
    let number = u64::from(Level::Navigate.number());
    swept.gate.take_on_machine(&[navigate]);
    // The yes alone, before anything is given: the debt stands already.
    says_yes(&swept, 1);
    assert!(swept.gate.machine_in_force().is_taken(navigate));
    assert_eq!(owed_on_disk(&swept), vec![number]);
    assert!(access_goes_on(&swept));
    assert!(levels_go_on(&swept));
    assert!(the_switch_goes_on(&swept));
    assert!(!swept.gate.machine_in_force().is_taken(navigate));
    assert_eq!(owed_on_disk(&swept), vec![number]);

    // The run ends here, without a word. The next one pays the debt at its
    // first look at what it owes.
    let next = next_run(&swept);
    next.log_machine_takings();
    assert!(next.machine_in_force().is_taken(navigate));
    assert!(!next.settings().levels.navigate);
    assert_eq!(owed_on_disk(&swept), Vec::<u64>::new());
    // And it is paid once: a run after that owes nothing.
    let after = next_run(&swept);
    after.log_machine_takings();
    assert_eq!(owed_on_disk(&swept), Vec::<u64>::new());
}

/// The same entry where the switch ends in order: there while something is
/// owed, gone once it is paid, and never there for a yes that gave nothing
/// back on the machine. Finding L5: after a vault lock the debt waited for
/// the next minute, in memory alone. The production change this fails for:
/// the entry staying for good (the next run would take a level the user gave
/// back since), or being written for every yes.
#[test]
fn the_debt_is_written_down_only_while_it_is_owed() {
    let navigate = MachineItem::Level(Level::Navigate);
    let number = u64::from(Level::Navigate.number());
    type End = fn(&Gate);
    let ends: [(&str, End); 2] = [
        ("off", |gate| {
            gate.set_open(false);
        }),
        ("vault", |gate| gate.vault_was_locked()),
    ];
    for (how, ends) in ends {
        let swept = swept_with(AccessSettings::default());
        swept.gate.take_on_machine(&[navigate]);
        ai_may_work(&swept, 1);
        assert_eq!(owed_on_disk(&swept), vec![number], "{how}");
        ends(&swept.gate);
        // What the window does behind a vault lock, and what "off" did.
        swept.gate.log_machine_takings();
        assert!(swept.gate.machine_in_force().is_taken(navigate), "{how}");
        assert_eq!(owed_on_disk(&swept), Vec::<u64>::new(), "{how}");
    }

    // Nothing was off for the machine: nothing is owed, and nothing written.
    let swept = swept_with(AccessSettings::default());
    ai_may_work(&swept, 1);
    assert_eq!(owed_on_disk(&swept), Vec::<u64>::new());
    swept.gate.set_open(false);
    assert_eq!(owed_on_disk(&swept), Vec::<u64>::new());
}

/// Findings L3 and L4: the switch on, and nothing works. The production
/// change this fails for: the switch going on or staying on without a level,
/// or a part of the list staying on without the switch.
#[test]
fn the_switch_is_on_with_all_of_it_or_not_at_all() {
    // The levels came to nothing.
    let swept = swept_with(AccessSettings::default());
    says_yes(&swept, 1);
    assert!(access_goes_on(&swept));
    assert!(!the_switch_goes_on(&swept));
    assert!(!swept.gate.open_mode());
    assert_eq!(swept.gate.settings(), AccessSettings::default());

    // "Switch all levels off", and a preset that only lets read.
    for taken in [&Level::ALL[..], &Level::ALL[1..]] {
        let swept = swept_with(AccessSettings::default());
        ai_may_work(&swept, 1);
        let items: Vec<MachineItem> = taken.iter().copied().map(MachineItem::Level).collect();
        swept.gate.take_on_machine(&items);
        assert!(!swept.gate.open_mode());
        assert!(!swept.gate.settings().enabled);
        assert!(!swept.gate.auto_mode(PANE));
        swept.gate.log_machine_takings();
        let log = swept.log.0.lock().unwrap();
        let ends = log.iter().filter(|entry| entry.tool == OPEN_OFF);
        assert_eq!(ends.count(), 1);
    }
}

type NoOf = fn(&Gate);

/// Finding M3, at the gate: a text is on its way to the agent, and the user
/// says no. The production change this fails for: what let the call go in
/// staying good after what it rests on is gone. What the core does with it:
/// `src/core/talk_to_tests.rs`.
#[tokio::test]
async fn a_no_ends_what_lets_a_text_go_in_that_is_on_its_way() {
    let nos: [(&str, NoOf); 10] = [
        // Finding M2 of the review of `d5067bfd..52146341`: these three
        // were no "no" for a text on its way.
        ("the level of the pane", |gate| {
            gate.set_pane_level(PANE, Level::Write);
        }),
        ("the level of a client", |gate| {
            gate.finish(gate.begin(UserChange::ClientLevel {
                client: A_CLIENT.to_owned(),
                highest: Level::Read,
            }));
        }),
        ("a client removed", |gate| {
            gate.remove_client(A_CLIENT);
        }),
        ("closed", |gate| gate.set_isolated(PANE, true)),
        ("off", |gate| {
            gate.set_open(false);
        }),
        ("all off", |gate| {
            gate.finish(gate.begin(UserChange::AutoModeAllOff));
        }),
        ("vault", |gate| gate.vault_was_locked()),
        ("access", |gate| {
            gate.set_settings(AccessSettings {
                enabled: false,
                ..gate.settings()
            });
        }),
        ("a level", |gate| {
            gate.take_on_machine(&[MachineItem::Level(Level::Run)]);
        }),
        ("the approvals", |gate| {
            gate.take_on_machine(&[MachineItem::Standing]);
        }),
    ];
    for (what, says_no) in nos {
        let swept = swept();
        open(&swept);
        let gate = Arc::clone(&swept.gate);
        *swept.window.while_talking.lock().unwrap() = Some((0, Box::new(move || says_no(&gate))));
        swept.call(text(PANE, "hello\r")).await;
        let permit = swept.window.permit.lock().unwrap().clone();
        let permit = permit.expect("the text was handed over");
        assert!(!permit.holds(), "{what}");
    }
    // Another pane that is closed is no reason.
    let swept = swept();
    open(&swept);
    let gate = Arc::clone(&swept.gate);
    let other = Box::new(move || gate.set_isolated(OTHER, true));
    *swept.window.while_talking.lock().unwrap() = Some((0, other));
    swept.call(text(PANE, "hello\r")).await;
    let permit = swept.window.permit.lock().unwrap().clone();
    assert!(permit.expect("the text was handed over").holds());
    // Nor is a lower level for another pane.
    let swept = swept_gate::swept();
    open(&swept);
    let gate = Arc::clone(&swept.gate);
    let other = Box::new(move || {
        gate.set_pane_level(OTHER, Level::Read);
    });
    *swept.window.while_talking.lock().unwrap() = Some((0, other));
    swept.call(text(PANE, "hello\r")).await;
    let permit = swept.window.permit.lock().unwrap().clone();
    assert!(permit.expect("the text was handed over").holds());
}

/// Finding M2, the fourth way: the user presses "Disconnect", or the client
/// goes, while its text waits for the Enter. The production change this fails
/// for: what is left of the call going on with a permit that holds, so that
/// the Enter goes in seconds after the client is gone from the page.
#[tokio::test]
async fn a_client_that_goes_takes_its_enter_with_it() {
    let swept = swept();
    open(&swept);
    swept.window.talk_stays.store(true, Ordering::SeqCst);
    // The connection ends while the core has the text: the call is dropped.
    let call = swept.call_on(CLIENT, text(PANE, "hello\r"));
    let gone = tokio::time::timeout(std::time::Duration::from_secs(2), call).await;
    assert!(gone.is_err(), "the call was answered: {gone:?}");
    let permit = swept.window.permit.lock().unwrap().clone();
    let permit = permit.expect("the text was handed over");
    assert!(!permit.holds());

    // One that stays has its permit to the end.
    let swept = swept_gate::swept();
    open(&swept);
    swept.call_on(CLIENT, text(PANE, "hello\r")).await;
    let permit = swept.window.permit.lock().unwrap().clone();
    assert!(permit.expect("the text was handed over").holds());
}

/// Finding H1: the bar promised a question about each pane a client opens on
/// an SSH host, and the pane was open before it was answered, whatever the
/// answer. There is no such question any more (the owner's word: "Ein
/// Schalter für alles"). The production change this fails for: the pane
/// staying shut although the one switch is on, in whichever order the window
/// and the client's call come; the question about the connecting itself
/// going with it; or the pane being open while the switch is off.
#[tokio::test]
async fn a_pane_a_client_opens_on_a_host_is_open_with_the_switch_and_only_with_it() {
    let connect = || Tool::ConnectProfile {
        profile: "0123456789abcdef0123456789abcdef".to_owned(),
        name: None,
    };
    for told_first in [false, true] {
        let swept = swept();
        assert!(swept.gate.set_open_unticketed(true));
        if told_first {
            assert!(swept.gate.open_takes(OPENED, PaneSite::Ssh));
        }
        swept.call_on(CLIENT, connect()).await;
        assert_eq!(questions(&swept), 1, "whether it may connect");
        assert!(swept.gate.open_takes(OPENED, PaneSite::Ssh));
        assert!(swept.gate.auto_mode(OPENED));
        // A no for this one pane is one, and is no question.
        swept.gate.set_auto_mode(OPENED, PaneSite::Ssh, false);
        assert!(!swept.gate.open_takes(OPENED, PaneSite::Ssh));
        assert_eq!(questions(&swept), 1);
    }

    let swept = swept();
    swept.call_on(CLIENT, connect()).await;
    assert_eq!(questions(&swept), 1, "whether it may connect");
    assert!(!swept.gate.open_takes(OPENED, PaneSite::Ssh));
    assert!(!swept.gate.auto_mode(OPENED));
}
