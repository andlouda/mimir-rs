//! `rm` asks every time, and above all `rm` of `/` or `~` (`docs/SPEC.md`,
//! "Befehle prüfen statt Enter erlauben", "`rm` und `ssh` fragen
//! grundsätzlich"; the owner on 24 December 2026: "komplett / oder ~ soll
//! auf jeden fall nachgefragt wreden"): whatever is switched on that lets
//! other commands through unasked.

use mimir_core::access::{Allows, DeveloperMode, PaneSite};
use mimir_core::command::Danger;
use mimir_proto::control::{ServerMessage, Tool};

#[path = "support/swept_gate.rs"]
mod swept_gate;

use swept_gate::{swept, Swept};

const PANE: u64 = 1;

/// `rm` of everything, in the ways it is written.
const EVERYTHING: [&str; 10] = [
    "rm -rf /",
    "rm -r -f /",
    "/bin/rm -rf /",
    "sudo rm -rf /",
    "rm -rf ~",
    "rm -rf ~/",
    "rm -rf $HOME",
    "rm -rf ~/*",
    "rm -rf /*",
    "cd / && rm -rf .",
];

/// Every state of the switches of the developer mode.
fn every_mode() -> Vec<DeveloperMode> {
    let mut modes = Vec::new();
    for on in [false, true] {
        for ssh in [false, true] {
            for off_at_start in [false, true] {
                modes.push(DeveloperMode {
                    on,
                    ssh,
                    off_at_start,
                });
            }
        }
    }
    modes
}

fn questions(swept: &Swept) -> usize {
    swept.window.asked.lock().unwrap().len()
}

async fn run(swept: &Swept, command: &str) -> ServerMessage {
    let tool = Tool::RunCommand {
        pane: PANE,
        command: command.to_owned(),
    };
    swept.call(tool).await
}

/// The user says yes to every question here, and a yes for one time is no
/// yes for the next.
///
/// Fails if a switch, a mode or a rule covers a command with
/// `Danger::Remove` (`Gate::permission_for`), or if the judge no longer
/// finds the danger.
#[tokio::test]
async fn rm_of_everything_asks_in_every_mode_and_every_time() {
    for mode in every_mode() {
        let swept = swept();
        swept.gate.set_developer_unticketed(mode);
        assert_eq!(swept.gate.developer().ssh_free(), mode.on && mode.ssh);
        assert!(swept
            .gate
            .set_simple_commands_unticketed(PANE, PaneSite::Local, true));
        // What the switch is for does run unasked: the gate is as open as
        // it gets, and the questions below come from the command.
        let answer = run(&swept, "ls").await;
        assert!(matches!(answer, ServerMessage::Done { .. }), "{answer:?}");
        assert_eq!(questions(&swept), 0, "{mode:?}");

        for command in EVERYTHING {
            for time in ["first", "second"] {
                let before = questions(&swept);
                let answer = run(&swept, command).await;
                assert_eq!(
                    questions(&swept),
                    before + 1,
                    "{command}, {time} time, {mode:?}: {answer:?}"
                );
            }
        }
    }
}

/// No rule for `rm` can be made that would let it through for good.
#[tokio::test]
async fn no_lasting_rule_covers_rm() {
    let swept = swept();
    for beginning in [&["rm"][..], &["rm", "-rf"], &["rm", "-rf", "/"]] {
        let words = beginning.iter().map(|word| (*word).to_owned()).collect();
        assert!(
            !swept.gate.add_rule(&Allows::Command(words)),
            "{beginning:?}"
        );
    }
    assert!(swept.gate.rules().is_empty());
}

/// The judge names the danger whatever the user's own patterns are; what
/// has a danger no permission may cover.
#[test]
fn the_judge_calls_rm_of_everything_a_danger() {
    for command in EVERYTHING {
        let judgment = mimir_core::command::judge(command, &[]);
        assert!(judgment.dangers.contains(&Danger::Remove), "{command}");
        assert!(!judgment.may_be_ruled(), "{command}");
        assert!(!judgment.only_remote(), "{command}");
    }
}
