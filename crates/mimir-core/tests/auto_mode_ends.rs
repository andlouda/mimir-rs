//! What ends auto mode of a pane, and which pane takes it over
//! (`docs/SPEC.md`, "Automodus eines Panes", "Einschalten, Ausschalten,
//! Ende" and "Panes, die ein KI-Client öffnet").

use std::sync::Arc;

use mimir_core::access::{
    DeveloperMode, Gate, Knock, PaneSite, Peer, Service, UserChange, AUTO_INHERITED, AUTO_OFF,
};
use mimir_core::audit::AuditLog;
use mimir_proto::control::{Level, RefusalCode, ServerMessage, Tool, PROTOCOL};

#[path = "support/swept_gate.rs"]
mod swept_gate;

use swept_gate::{swept, Swept};

const PANE: u64 = 1;
const OTHER: u64 = 2;
/// The pane the window of the tests opens for every call that opens one.
const OPENED: u64 = 9;
/// The connection of the client that opens panes.
const CLIENT: u64 = 7;

fn auto(swept: &Swept, pane: u64) {
    assert!(swept
        .gate
        .set_auto_mode_unticketed(pane, PaneSite::Local, true));
}

fn open(beside: Option<u64>) -> Tool {
    Tool::OpenPane {
        beside,
        side: None,
        name: None,
    }
}

/// The ends in the log: the pane, and why.
fn ends(swept: &Swept) -> Vec<(u64, Option<String>)> {
    let log = swept.log.0.lock().unwrap();
    log.iter()
        .filter(|entry| entry.tool == AUTO_OFF)
        .map(|entry| (entry.pane.unwrap(), entry.allowed_by.clone()))
        .collect()
}

fn why(word: &str) -> Option<String> {
    Some(word.to_owned())
}

/// Opens a pane out of the pane of the tests and has it take auto mode over,
/// as the window does.
async fn heir(swept: &Swept, beside: u64) -> bool {
    swept.call_on(CLIENT, open(Some(beside))).await;
    swept.gate.inherit_auto_mode(OPENED)
}

/// The production change this fails for: switching off not holding at once,
/// or not being logged.
#[test]
fn switching_off_holds_at_the_click_and_is_logged() {
    let swept = swept();
    auto(&swept, PANE);
    let begun = swept.gate.begin(UserChange::AutoMode {
        pane: PANE,
        site: PaneSite::Local,
        on: false,
    });
    // Before anything is finished or written.
    assert!(!swept.gate.auto_mode(PANE));
    assert!(swept.gate.auto_switched().is_empty());
    swept.gate.finish(begun);
    assert_eq!(ends(&swept), [(PANE, None)]);
}

/// Finding H3: the user's no was refused while the vault was locked, and
/// came back with it. The production change this fails for: auto mode
/// surviving a locked vault, being switched on with it, or a no waiting for
/// it.
#[test]
fn locking_the_vault_ends_auto_mode_for_good() {
    let swept = swept();
    auto(&swept, PANE);
    swept.place.lock();
    assert!(!swept.gate.set_auto_mode(PANE, PaneSite::Local, false));
    assert!(swept.gate.auto_switched().is_empty(), "a no needs no vault");

    // And where nobody said no, the lock itself ends it.
    swept.place.unlock();
    auto(&swept, PANE);
    swept.place.lock();
    assert!(!swept.gate.auto_mode(PANE));
    assert!(!swept
        .gate
        .set_auto_mode_unticketed(PANE, PaneSite::Local, true));
    swept.place.unlock();
    assert!(!swept.gate.auto_mode(PANE), "it does not come back");
    swept.gate.log_auto_ends();
    assert_eq!(ends(&swept), [(PANE, None), (PANE, why("vault_locked"))]);
}

/// The production change this fails for: a lock nobody looked at in between
/// not ending it.
#[test]
fn a_lock_that_is_only_told_ends_it_too() {
    let swept = swept();
    auto(&swept, PANE);
    swept.gate.vault_was_locked();
    assert!(!swept.gate.auto_mode(PANE));
    swept.gate.log_auto_ends();
    assert_eq!(ends(&swept), [(PANE, why("vault_locked"))]);
}

/// The production change this fails for: an isolated pane keeping auto
/// mode, or getting it.
#[test]
fn isolating_ends_auto_mode_and_an_isolated_pane_gets_none() {
    let swept = swept();
    auto(&swept, PANE);
    swept.gate.set_isolated(PANE, true);
    assert!(!swept.gate.auto_mode(PANE));
    assert_eq!(ends(&swept), [(PANE, why("pane_isolated"))]);
    assert!(!swept
        .gate
        .set_auto_mode_unticketed(PANE, PaneSite::Local, true));
    // Let go again, it does not come back by itself.
    swept.gate.set_isolated_unticketed(PANE, false);
    assert!(!swept.gate.auto_mode(PANE));
}

/// Finding M3: the window sends `PaneForgotten` for a pane that closed, and
/// the end was in no log on that way. The production change this fails for:
/// any way a closed pane goes that does not write it.
#[test]
fn closing_the_pane_ends_auto_mode_on_the_way_the_window_takes() {
    let swept = swept();
    auto(&swept, PANE);
    let begun = swept.gate.begin(UserChange::PaneForgotten(PANE));
    assert!(swept.gate.auto_mode_panes().is_empty());
    swept.gate.finish(begun);
    assert_eq!(ends(&swept), [(PANE, why("pane_closed"))]);
}

/// The production change this fails for: a pane on a host having auto mode
/// without the developer mode's switch SSH, keeping it when that goes, or
/// ending without its entry (finding M6).
#[test]
fn on_a_host_auto_mode_needs_the_switch_ssh_and_ends_with_it() {
    let swept = swept();
    let on_a_host = |on| swept.gate.set_auto_mode_unticketed(PANE, PaneSite::Ssh, on);
    assert!(!on_a_host(true));
    let free = DeveloperMode {
        on: true,
        ssh: true,
        off_at_start: true,
    };
    swept.gate.set_developer_unticketed(free);
    assert!(on_a_host(true));
    auto(&swept, OTHER);
    swept
        .gate
        .set_developer_unticketed(DeveloperMode { ssh: false, ..free });
    assert_eq!(swept.gate.auto_switched(), [OTHER], "a local pane keeps it");
    assert_eq!(ends(&swept), [(PANE, why("ssh_switched_off"))]);
    swept.gate.set_developer_unticketed(free);
    assert!(!swept.gate.auto_mode(PANE), "it does not come back");
}

/// The production change this fails for: a second gate on the same store
/// (another window, the next run) finding auto mode, or the orderly end of a
/// run leaving no entry.
#[test]
fn auto_mode_is_in_no_store_and_ends_with_the_run() {
    let swept = swept();
    let before = swept.protected();
    auto(&swept, PANE);
    let second = Gate::new(swept.window.clone(), swept.log.clone());
    second.use_seals(swept.seals.clone());
    second.use_store(swept.store.clone(), swept.directory.path().to_owned());
    assert!(second.auto_mode_panes().is_empty());
    // Every yes proves first that a later no could be written, and leaves the
    // mark of it in the store (`LaterNo`): it takes a right away or none, and
    // is no word about auto mode.
    let marks = swept.directory.path().join("awaits_confirmation");
    for file in std::fs::read_dir(marks).unwrap() {
        let kept = std::fs::read_to_string(file.unwrap().path()).unwrap();
        let kept: serde_json::Value = serde_json::from_str(&kept).unwrap();
        assert_eq!(kept["value"]["kind"], "later_no", "{kept}");
    }
    let mut changed = swept_gate::changed(&before, &swept.protected());
    changed.retain(|one| !one.starts_with("the file awaits_confirmation/"));
    assert_eq!(
        changed,
        ["the panes in auto mode"],
        "nothing was written that could bring it back"
    );
    swept.gate.end_auto_with_the_run();
    assert_eq!(ends(&swept), [(PANE, why("run_ended"))]);
    assert!(swept.gate.auto_switched().is_empty());
}

/// The production change this fails for: the tool for it not ending it, its
/// heirs staying, or an isolated pane being told apart from a missing one.
#[tokio::test]
async fn a_client_may_say_the_no() {
    let swept = swept();
    auto(&swept, PANE);
    assert!(heir(&swept, PANE).await);
    let answer = swept.call(Tool::EndAutoMode { pane: PANE }).await;
    assert!(matches!(answer, ServerMessage::Done { .. }), "{answer:?}");
    assert!(swept.gate.auto_switched().is_empty());
    assert_eq!(
        ends(&swept),
        [(PANE, why("by_client")), (OPENED, why("from_pane:1"))]
    );
    // One without it stays as it is.
    let answer = swept.call(Tool::EndAutoMode { pane: OTHER }).await;
    assert!(matches!(answer, ServerMessage::Done { .. }), "{answer:?}");
    swept.gate.set_isolated(OTHER, true);
    let isolated = swept.call(Tool::EndAutoMode { pane: OTHER }).await;
    let missing = swept.call(Tool::EndAutoMode { pane: 404 }).await;
    assert_eq!(isolated, missing);
    assert!(matches!(
        isolated,
        ServerMessage::Refused {
            code: RefusalCode::UnknownPane,
            ..
        }
    ));
}

/// The production change this fails for: a pane a client opens beside a
/// local pane in auto mode not taking it over, or without its entry before.
#[tokio::test]
async fn a_pane_opened_from_one_in_auto_mode_takes_it_over() {
    let swept = swept();
    auto(&swept, PANE);
    let gate = Arc::clone(&swept.gate);
    // The window: it says "now" once the gate names the pane.
    let window = tokio::spawn(async move {
        while gate.auto_births().inherit.is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        gate.inherit_auto_mode(OPENED)
    });
    let opened = swept.call_on(CLIENT, open(Some(PANE))).await;
    assert!(window.await.unwrap());
    assert!(
        matches!(
            opened,
            ServerMessage::Opened {
                pane: OPENED,
                auto_mode: true,
                ..
            }
        ),
        "the answer says it: {opened:?}"
    );
    let log = swept.log.0.lock().unwrap();
    let entry = log
        .iter()
        .find(|entry| entry.tool == AUTO_INHERITED)
        .expect("the entry");
    assert_eq!(entry.pane, Some(OPENED));
    assert_eq!(entry.allowed_by.as_deref(), Some("from_pane:1"));
}

/// Finding M2 of the second review: the new pane took the first directory it
/// was seen in for its own, which was the home. The production change this
/// fails for: an heir with a wider floor than the pane it comes from, one that
/// begins at home, or one that begins where that pane does not stand.
#[tokio::test]
async fn an_heir_begins_in_the_directory_of_its_origin_and_has_its_floor() {
    let place = tempfile::tempdir().unwrap();
    let project = place.path().join("proj");
    std::fs::create_dir_all(project.join("src")).unwrap();
    let text = |path: &std::path::Path| path.to_str().unwrap().to_owned();
    let stands_in = |swept: &Swept, directory: String| {
        *swept.window.stands.lock().unwrap() = Some(directory);
    };
    let swept = swept();
    stands_in(&swept, text(&project));
    auto(&swept, PANE);
    // The first look keeps where auto mode began; then the shell goes down.
    let ls = |pane| Tool::RunCommand {
        pane,
        command: "ls".to_owned(),
    };
    swept.call(ls(PANE)).await;
    stands_in(&swept, text(&project.join("src")));
    assert!(heir(&swept, PANE).await);
    let opened_in = swept.window.opened_in.lock().unwrap().clone();
    assert_eq!(opened_in, Some(text(&project.join("src"))));

    // Pane 9 is none the window of the tests lists, so the gate's own word on
    // its ground is asked: the way of the hook asks the same.
    let may = |directory: String| {
        stands_in(&swept, directory.clone());
        swept.gate.clone().auto_for_hooks(OPENED, Some(directory))
    };
    // First where it must not: an heir that takes the first place it is seen in
    // would be let off there.
    assert!(!may(text(place.path())).await, "above it");
    assert!(may(text(&project)).await, "where the origin began");
    assert!(may(text(&project.join("src"))).await);
    assert!(!may("/home/dev".to_owned()).await, "the home");
}

/// The production change this fails for: an heir of a pane nobody could look at
/// taking the first directory it is seen in itself for its floor.
#[tokio::test]
async fn an_heir_of_a_pane_nobody_could_look_at_has_no_floor() {
    let place = tempfile::tempdir().unwrap();
    let there = place.path().to_str().unwrap().to_owned();
    let swept = swept();
    *swept.window.stands.lock().unwrap() = None;
    auto(&swept, PANE);
    assert!(heir(&swept, PANE).await);
    *swept.window.stands.lock().unwrap() = Some(there.clone());
    let gate = swept.gate.clone();
    assert!(!gate.auto_for_hooks(OPENED, Some(there)).await);
}

/// The production change this fails for: a pane beside another one beginning
/// at home where the system says where that one stands, or beginning in a
/// directory that is not there, that is Mimir's, or that a pane on a host or
/// an isolated one stands in.
#[tokio::test]
async fn a_pane_beside_another_begins_where_that_one_stands() {
    let place = tempfile::tempdir().unwrap();
    let there = place.path().to_str().unwrap().to_owned();
    for (stands, begins) in [
        (Some(there.clone()), true),
        (Some(format!("{there}/gone")), false),
        (Some("/home/dev/.local/share/mimir-rs".to_owned()), false),
        (None, false),
    ] {
        let swept = swept();
        *swept.window.stands.lock().unwrap() = stands.clone();
        swept.call_on(CLIENT, open(Some(PANE))).await;
        let opened_in = swept.window.opened_in.lock().unwrap().clone();
        assert_eq!(opened_in, stands.filter(|_| begins));
        assert_eq!(swept.window.carried.lock().unwrap().len(), 1, "opened");
    }
    let swept = swept();
    *swept.window.stands.lock().unwrap() = Some(there);
    swept
        .gate
        .set_pane_profile(PANE, "0123456789abcdef0123456789abcdef".to_owned());
    swept.call_on(CLIENT, open(Some(PANE))).await;
    assert_eq!(
        *swept.window.opened_in.lock().unwrap(),
        None,
        "a host's path"
    );
}

/// The pane the client itself runs in counts before the one it names, and
/// also where it names none. The production change this fails for: the
/// owner's own case (an agent in an auto pane opens a pane) asking.
#[tokio::test]
async fn the_pane_the_client_runs_in_counts_without_a_name() {
    let swept = swept();
    let made = swept
        .gate
        .make_client_unticketed("laptop", Level::Run)
        .expect("the client is made");
    let key = made.key.for_hello();
    let peer = Peer::of_number(std::process::id()).expect("this process");
    let knock = Knock {
        connection: CLIENT,
        peer: Some(&peer),
        protocol: PROTOCOL,
        role: "mcp",
        name: "claude-code",
        key: Some(&key),
    };
    let (client, _) = swept.gate.hello_from(&knock).await.expect("let in");
    auto(&swept, PANE);
    for (runs_in, inherits) in [(Some(PANE), true), (Some(OTHER), false), (None, false)] {
        *swept.window.runs_in.lock().unwrap() = runs_in;
        swept.gate.call_from(CLIENT, &client, 1, open(None)).await;
        let births = swept.gate.auto_births();
        assert_eq!(births.inherit.contains(&OPENED), inherits, "{runs_in:?}");
        assert_eq!(births.offer.contains(&OPENED), !inherits, "{runs_in:?}");
        swept.gate.auto_offer_settled(OPENED);
    }
    // Where it is known that the client runs in a pane without auto mode,
    // naming one that has it gives nothing.
    *swept.window.runs_in.lock().unwrap() = Some(OTHER);
    swept
        .gate
        .call_from(CLIENT, &client, 1, open(Some(PANE)))
        .await;
    assert!(swept.gate.auto_births().inherit.is_empty());
}

/// Finding M1: a pane opened beside one without auto mode got it without a
/// question once the other one had it. The production change this fails for:
/// what is looked at being the moment of the taking over, not of the opening.
#[tokio::test]
async fn a_pane_that_was_there_takes_nothing_over() {
    let swept = swept();
    auto(&swept, OTHER);
    swept.call_on(CLIENT, open(Some(PANE))).await;
    // The user says yes to the pane beside it later.
    auto(&swept, PANE);
    let births = swept.gate.auto_births();
    assert!(births.inherit.is_empty());
    assert_eq!(births.offer, [OPENED]);
    assert!(!swept.gate.inherit_auto_mode(OPENED));
    // Nor does one the gate did not see opened, whatever the window says.
    assert!(!swept.gate.inherit_auto_mode(3));
    assert_eq!(swept.gate.auto_switched(), [PANE, OTHER]);
    swept.gate.auto_offer_settled(OPENED);
    assert!(swept.gate.auto_births().offer.is_empty());
}

/// The production change this fails for: the pane it comes from having ended
/// its auto mode, and the new one taking it over all the same, also after
/// the user switched it on there again.
#[tokio::test]
async fn nothing_is_taken_over_once_it_ended_where_it_came_from() {
    let swept = swept();
    auto(&swept, PANE);
    auto(&swept, OTHER);
    swept.call_on(CLIENT, open(Some(PANE))).await;
    swept.gate.set_auto_mode(PANE, PaneSite::Local, false);
    assert!(!swept.gate.inherit_auto_mode(OPENED));
    auto(&swept, PANE);
    assert!(!swept.gate.inherit_auto_mode(OPENED));
    assert!(!swept.gate.auto_mode(OPENED));
}

/// Finding M2: switching a pane off left those on that had it from there.
/// The production change this fails for: any end that does not go on to the
/// panes that took it over, and to theirs.
#[tokio::test]
async fn every_end_takes_the_heirs_along() {
    for how in ["off", "isolated", "closed"] {
        let swept = swept();
        auto(&swept, PANE);
        auto(&swept, OTHER);
        assert!(heir(&swept, PANE).await);
        match how {
            "off" => {
                swept.gate.set_auto_mode(PANE, PaneSite::Local, false);
            }
            "isolated" => swept.gate.set_isolated(PANE, true),
            _ => swept.gate.forget_pane(PANE),
        }
        assert_eq!(swept.gate.auto_switched(), [OTHER], "{how}");
        let ends = ends(&swept);
        assert_eq!(ends.len(), 2, "{how}: {ends:?}");
        assert_eq!(ends[1], (OPENED, why("from_pane:1")), "{how}");
    }
    // The other way round nothing ends.
    let swept = swept();
    auto(&swept, PANE);
    assert!(heir(&swept, PANE).await);
    swept.gate.set_auto_mode(OPENED, PaneSite::Local, false);
    assert_eq!(swept.gate.auto_switched(), [PANE]);
}

/// Finding M7, and the owner's ruling for hosts: a pane on a host never
/// takes auto mode over, it is offered once, or barred where a yes could
/// come to nothing.
#[tokio::test]
async fn a_pane_on_a_host_is_offered_or_barred_and_takes_nothing_over() {
    let swept = swept();
    auto(&swept, PANE);
    let connect = || Tool::ConnectProfile {
        profile: "0123456789abcdef0123456789abcdef".to_owned(),
        name: None,
    };
    swept.call_on(CLIENT, connect()).await;
    let births = swept.gate.auto_births();
    assert_eq!(births.barred, [OPENED]);
    assert!(births.offer.is_empty() && births.inherit.is_empty());

    swept.gate.set_developer_unticketed(DeveloperMode {
        on: true,
        ssh: true,
        off_at_start: true,
    });
    let births = swept.gate.auto_births();
    assert_eq!(births.offer, [OPENED]);
    assert!(births.barred.is_empty() && births.inherit.is_empty());
    assert!(!swept.gate.inherit_auto_mode(OPENED));
}

/// The production change this fails for: a word of auto mode the log on disk
/// does not take, or does not give back.
#[test]
fn the_log_on_disk_takes_every_word_of_auto_mode() {
    let directory = tempfile::tempdir().unwrap();
    let log = Arc::new(AuditLog::open(directory.path()).unwrap());
    let window = Arc::new(swept_gate::YesWindow::default());
    let gate = Gate::new(window, log.clone());
    // Each in a pane of its own: a closed or isolated one gets it no more.
    for (pane, end) in (1..).zip(["off", "isolated", "closed", "vault", "run"]) {
        assert!(
            gate.set_auto_mode_unticketed(pane, PaneSite::Local, true),
            "{end}"
        );
        match end {
            "off" => {
                gate.set_auto_mode(pane, PaneSite::Local, false);
            }
            "isolated" => gate.set_isolated(pane, true),
            "closed" => gate.forget_pane(pane),
            "vault" => gate.vault_was_locked(),
            _ => gate.end_auto_with_the_run(),
        }
        gate.log_auto_ends();
    }
    let kept = log.recent(100).expect("the log reads");
    assert_eq!(kept.damaged, 0);
    let said: Vec<Option<String>> = kept
        .entries
        .iter()
        .filter(|entry| entry.tool == AUTO_OFF)
        .map(|entry| entry.allowed_by.clone())
        .collect();
    for word in ["pane_isolated", "pane_closed", "vault_locked", "run_ended"] {
        assert!(said.contains(&why(word)), "{word}: {said:?}");
    }
    assert!(said.contains(&None), "the user's own");
}

/// The production change this fails for: "all off" leaving a pane in auto
/// mode, one without its entry, or a pane that was still to take it over.
#[tokio::test]
async fn all_off_ends_it_everywhere_and_for_what_was_to_take_it_over() {
    let swept = swept();
    auto(&swept, PANE);
    auto(&swept, OTHER);
    swept.call_on(CLIENT, open(Some(PANE))).await;
    let begun = swept.gate.begin(UserChange::AutoModeAllOff);
    assert!(swept.gate.auto_switched().is_empty(), "at the click");
    assert!(!swept.gate.inherit_auto_mode(OPENED));
    swept.gate.finish(begun);
    assert_eq!(ends(&swept), [(PANE, None), (OTHER, None)]);
}
