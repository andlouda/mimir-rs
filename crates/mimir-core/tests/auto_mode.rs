//! Auto mode of a pane (`docs/SPEC.md`, "Automodus eines Panes"): what it
//! lets through unasked, what the hard list keeps asked, and who can switch
//! it on. What ends it and who takes it over: `tests/auto_mode_ends.rs`.

use mimir_core::access::{AccessSettings, PaneSite, UserChange, AUTO_ON, PANE_AUTO};
use mimir_core::audit::AuditOutcome;
use mimir_core::limits::MachineItem;
use mimir_proto::control::{Levels, RefusalCode, ServerMessage, Tool};

#[path = "support/swept_gate.rs"]
mod swept_gate;
#[path = "support/tool_sweep.rs"]
mod tool_sweep;

use swept_gate::{swept, Swept};

const PANE: u64 = 1;
const PROJECT: &str = "/home/dev/project";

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

fn stands_in(swept: &Swept, directory: &str) {
    *swept.window.stands.lock().unwrap() = Some(directory.to_owned());
}

/// Puts the pane of the tests into auto mode, as the user's yes would, with
/// its shell in a project.
fn auto(swept: &Swept) {
    stands_in(swept, PROJECT);
    assert!(swept
        .gate
        .set_auto_mode_unticketed(PANE, PaneSite::Local, true));
}

/// The production change this fails for: auto mode asking about what it is
/// for, or one entry of a command that ran for it not naming it.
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
        assert!(
            matches!(answer, ServerMessage::Done { .. }),
            "{command}: {answer:?}"
        );
        assert_eq!(questions(&swept), 0, "{command}");
    }
    let log = swept.log.0.lock().unwrap();
    let commands: Vec<_> = log
        .iter()
        .filter(|entry| entry.tool == "run_command")
        .collect();
    assert_eq!(commands.len(), 12, "allowed and done, each");
    for entry in commands {
        assert_eq!(entry.allowed_by.as_deref(), Some(PANE_AUTO), "{entry:?}");
        assert_eq!(entry.pane, Some(PANE));
    }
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
        "ssh host 'rm -rf /'",
        "sudo apt upgrade",
        "mkfs.ext4 /dev/sda1",
        "find . -delete",
        "tmux send-keys -t 3 ls Enter",
        "$CMD --all",
        "docker run -v /:/h ubuntu ls",
    ] {
        for time in ["first", "second"] {
            let before = questions(&swept);
            let answer = run(&swept, command).await;
            assert_eq!(
                questions(&swept),
                before + 1,
                "{command}, {time}: {answer:?}"
            );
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
    assert!(
        matches!(
            answer,
            ServerMessage::Refused {
                code: RefusalCode::Barred,
                ..
            }
        ),
        "{answer:?}"
    );
    assert_eq!(questions(&swept), 0);
}

/// Finding H2: the shell of a pane keeps a directory between two calls. The
/// production change this fails for: `rm` below a home, below a directory
/// the shell went to since auto mode began, or where nobody knows the
/// directory, running unasked.
#[tokio::test]
async fn below_counts_only_from_the_directory_auto_mode_began_in() {
    let swept = swept();
    auto(&swept);
    // The first look keeps the directory.
    run(&swept, "ls").await;
    for (directory, asks) in [
        (Some("/home/dev/project/crates"), false),
        (Some("/home/dev/project"), false),
        (Some("/home/dev/projects"), true),
        (Some("/srv/other"), true),
        (Some("/"), true),
        (Some("/home/dev"), true),
        (None, true),
        (Some("/home/dev/project"), false),
    ] {
        *swept.window.stands.lock().unwrap() = directory.map(str::to_owned);
        let before = questions(&swept);
        run(&swept, "rm -rf build").await;
        assert_eq!(
            questions(&swept) - before,
            usize::from(asks),
            "{directory:?}"
        );
    }
}

/// The production change this fails for: a pane whose directory nobody could
/// say when auto mode began taking a later one for it.
#[tokio::test]
async fn a_first_look_that_said_nothing_leaves_no_ground() {
    let swept = swept();
    assert!(swept
        .gate
        .set_auto_mode_unticketed(PANE, PaneSite::Local, true));
    run(&swept, "ls").await;
    stands_in(&swept, PROJECT);
    let before = questions(&swept);
    run(&swept, "rm -rf build").await;
    assert_eq!(questions(&swept), before + 1);
    // What does not hang on it runs on.
    run(&swept, "cargo build && cargo test").await;
    assert_eq!(questions(&swept), before + 1);
}

/// The production change this fails for: the directory of the shell not being
/// read in a pane without auto mode, where it makes the judgment stricter.
#[tokio::test]
async fn the_directory_of_the_shell_makes_every_judgment_stricter() {
    let swept = swept();
    assert!(swept
        .gate
        .set_simple_commands_unticketed(PANE, PaneSite::Local, true));
    stands_in(&swept, PROJECT);
    run(&swept, "grep -r x .").await;
    assert_eq!(questions(&swept), 0);
    // The home, and the keys with it.
    stands_in(&swept, "/home/dev");
    run(&swept, "grep -r x .").await;
    assert_eq!(questions(&swept), 1);
    stands_in(&swept, "/home/dev/.local/share");
    let answer = run(&swept, "cat mimir-rs/rules.json").await;
    assert!(
        matches!(
            answer,
            ServerMessage::Refused {
                code: RefusalCode::Barred,
                ..
            }
        ),
        "{answer:?}"
    );
}

/// Finding H3: a command that was decided before the user's no must not run
/// after it unasked. The production change this fails for: the last look
/// before a command is sent not asking for auto mode again.
#[tokio::test]
async fn a_no_between_the_decision_and_the_command_stops_it() {
    for what in ["off", "isolated", "elsewhere"] {
        let swept = swept();
        auto(&swept);
        run(&swept, "ls").await;
        swept.window.carried.lock().unwrap().clear();
        let gate = swept.gate.clone();
        let window = swept.window.clone();
        // The gate asks for the panes at first, and once more behind the log.
        *swept.window.meanwhile.lock().unwrap() = Some((
            1,
            Box::new(move || match what {
                "off" => {
                    gate.set_auto_mode(PANE, PaneSite::Local, false);
                }
                "isolated" => gate.set_isolated(PANE, true),
                _ => *window.stands.lock().unwrap() = Some("/home/dev".to_owned()),
            }),
        ));

        let answer = run(&swept, "rm -rf build").await;

        assert!(
            matches!(answer, ServerMessage::Refused { .. }),
            "{what}: {answer:?}"
        );
        assert!(swept.window.carried.lock().unwrap().is_empty(), "{what}");
        assert_eq!(questions(&swept), 0, "{what}");
        let log = swept.log.0.lock().unwrap();
        let last = log.iter().rev().find(|entry| entry.tool == "run_command");
        assert!(
            matches!(last.unwrap().outcome, AuditOutcome::Refused(_)),
            "{what}: the log says that it did not run"
        );
    }
}

/// Finding H2 of the second review: the row on the screen is not the line the
/// shell keeps. The production change this fails for: Enter running unasked
/// in a pane in auto mode, for whatever line.
#[tokio::test]
async fn enter_asks_every_time_in_auto_mode_too() {
    let swept = swept();
    auto(&swept);
    for line in [
        "$ cargo test",
        "$ !!",
        "$ rm -rf build",
        "done",
        "> EOF",
        "",
    ] {
        *swept.window.line.lock().unwrap() = Some(line.to_owned());
        for on_a_connection in [false, true] {
            let before = questions(&swept);
            let enter = Tool::SendEnter { pane: PANE };
            if on_a_connection {
                swept.call_on(7, enter).await;
            } else {
                swept.call(enter).await;
            }
            assert_eq!(questions(&swept), before + 1, "{line:?}");
        }
    }
    // Text with its own Enter, and the keys of level 4, always ask.
    *swept.window.line.lock().unwrap() = Some("$ ".to_owned());
    for tool in [
        Tool::WriteText {
            pane: PANE,
            text: "ls\n".to_owned(),
        },
        Tool::SendKey {
            pane: PANE,
            key: mimir_proto::control::NamedKey::Escape,
        },
    ] {
        let before = questions(&swept);
        swept.call(tool.clone()).await;
        assert_eq!(questions(&swept), before + 1, "{tool:?}");
    }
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
    let log = swept.log.0.lock().unwrap();
    assert!(log.iter().all(|entry| entry.tool != AUTO_ON));
}

/// The names of the tools and the wire first; then the behaviour: every tool
/// there is, carried out for a user who says yes to everything, puts no pane
/// into auto mode, whether another one is in it or not, and only the one tool
/// for it takes it away.
///
/// Fails if a tool switches it on, or if a tool is added that does (it has to
/// be given a call in `support/tool_sweep.rs`).
#[tokio::test]
async fn no_tool_switches_auto_mode_on() {
    for name in Tool::NAMES {
        assert!(!name.contains("auto") || name == "end_auto_mode", "{name}");
    }
    for wire in [
        r#"{"type":"set_auto_mode","pane":1,"on":true}"#,
        r#"{"type":"auto_mode","pane":1}"#,
        r#"{"type":"end_auto_mode","pane":1,"on":true}"#,
        r#"{"type":"end_auto_mode","pane":1,"end":false}"#,
        r#"{"type":"run_command","pane":1,"command":"ls","auto_mode":true}"#,
        r#"{"type":"open_pane","auto_mode":true}"#,
    ] {
        assert!(serde_json::from_str::<Tool>(wire).is_err(), "{wire}");
    }
    let names = tool_sweep::Names::usual();
    for on in [false, true] {
        for tool in tool_sweep::realistic(&names) {
            let swept = swept();
            if on {
                assert!(swept
                    .gate
                    .set_auto_mode_unticketed(names.pane, PaneSite::Local, true));
            }
            swept.call_on(1, tool.clone()).await;
            let ends = matches!(tool, Tool::EndAutoMode { .. });
            let expected: Vec<u64> = match on && !ends {
                true => vec![names.pane],
                false => Vec::new(),
            };
            assert_eq!(swept.gate.auto_switched(), expected, "{tool:?}, {on}");
        }
    }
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
    assert!(
        matches!(answer, ServerMessage::Refused { .. }),
        "{answer:?}"
    );
    assert!(swept.window.carried.lock().unwrap().is_empty());
}

/// The production change this fails for: auto mode going on while the user
/// has the standing approvals rest.
#[tokio::test]
async fn while_the_approvals_rest_everything_asks_in_auto_mode_too() {
    let swept = swept();
    auto(&swept);
    swept.gate.take_on_machine(&[MachineItem::Standing]);
    run(&swept, "ls").await;
    assert_eq!(questions(&swept), 1);
    let hooks = swept.gate.clone();
    assert!(!hooks.auto_for_hooks(PANE, Some(PROJECT.to_owned())).await);
    let ServerMessage::Access { auto_mode, .. } = swept.call(Tool::CurrentAccess {}).await else {
        panic!("no access");
    };
    assert!(auto_mode.is_empty(), "a client is told what holds");
}

/// Finding M1 of the second review: the hook took whatever directory its call
/// named. The production change this fails for: the hook of an agent being
/// let off where the gate would ask, because the call or the shell has left
/// the directory auto mode began in, or nobody says where they stand.
#[tokio::test]
async fn a_hook_is_let_off_only_where_auto_mode_began_or_below() {
    let swept = swept();
    let lets = |pane: u64, directory: Option<&str>| {
        let gate = swept.gate.clone();
        gate.auto_for_hooks(pane, directory.map(str::to_owned))
    };
    assert!(!lets(PANE, Some(PROJECT)).await, "not in auto mode");
    auto(&swept);
    for (directory, may) in [
        (Some(PROJECT), true),
        (Some("/home/dev/project/crates"), true),
        (Some("/home/dev/projects"), false),
        (Some("/home/dev"), false),
        (None, false),
    ] {
        assert_eq!(lets(PANE, directory).await, may, "{directory:?}");
    }
    assert!(!lets(2, Some(PROJECT)).await, "another pane");
    stands_in(&swept, "/home/dev");
    assert!(!lets(PANE, Some(PROJECT)).await, "the shell went elsewhere");
}

/// Finding H1 of the second review. The production change this fails for: a
/// line of the shell's history, or a file read into the shell, running
/// unasked by auto mode or by the switch for simple commands.
#[tokio::test]
async fn what_does_not_stand_on_the_line_asks_on_every_unasked_way() {
    for simple in [false, true] {
        let swept = swept();
        if simple {
            stands_in(&swept, PROJECT);
            assert!(swept
                .gate
                .set_simple_commands_unticketed(PANE, PaneSite::Local, true));
        } else {
            auto(&swept);
        }
        for command in ["!!", "!sudo", "^a^b", "fc -s rm", "source x.sh", "r rm"] {
            let before = questions(&swept);
            run(&swept, command).await;
            assert_eq!(questions(&swept), before + 1, "{command}, {simple}");
        }
    }
}

/// The production change this fails for: an answer about the panes not
/// naming those in auto mode, or naming an isolated one.
#[tokio::test]
async fn a_client_is_told_which_panes_are_in_auto_mode() {
    async fn told(swept: &Swept) -> [Vec<u64>; 3] {
        let ServerMessage::Access { auto_mode, .. } = swept.call(Tool::CurrentAccess {}).await
        else {
            panic!("no access");
        };
        let ServerMessage::Panes {
            auto_mode: listed, ..
        } = swept.call(Tool::ListPanes {}).await
        else {
            panic!("no panes");
        };
        let ServerMessage::PaneRights { panes, .. } = swept.call(Tool::ListPaneRights {}).await
        else {
            panic!("no rights");
        };
        let rights = panes
            .iter()
            .filter(|rights| rights.auto_mode)
            .map(|rights| rights.pane)
            .collect();
        [auto_mode, listed, rights]
    }
    let swept = swept();
    assert_eq!(told(&swept).await, [const { Vec::<u64>::new() }; 3]);
    auto(&swept);
    assert_eq!(told(&swept).await, [vec![PANE], vec![PANE], vec![PANE]]);
    swept.gate.set_isolated(PANE, true);
    assert_eq!(told(&swept).await, [const { Vec::<u64>::new() }; 3]);
}
