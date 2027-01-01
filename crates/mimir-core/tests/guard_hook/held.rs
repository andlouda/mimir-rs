//! The hooks of SSH hosts do not hold (`docs/SPEC.md`, "Wer am Socket
//! antwortet", point 4; finding H2 of the review of `w-ask`): on a host
//! nothing proves to the checker who answers at the forwarded socket, so a
//! yes from there must never become "allow".

use super::*;

/// Answers a check with a question about `rm`, and everything else with
/// "yes": what a process that took the place of the forwarded socket would
/// say to have a call allowed.
fn says_yes_to_everything(stream: UnixStream) {
    let line = read_line(&stream);
    let mut stream = stream;
    let read: Value = serde_json::from_slice(&line).unwrap_or(Value::Null);
    let answer: &[u8] = if read.get("check").is_some() && read.get("hold").is_none() {
        b"ask rm\n"
    } else {
        b"yes\n"
    };
    let _ = stream.write_all(answer);
}

/// The production change this fails for: the entry a setup writes on a host
/// being another one than the entry that asks, while the hooks of hosts do
/// not hold; or a script turning a "yes" of its socket into anything but the
/// question it asked before.
#[test]
fn on_a_host_nothing_the_socket_says_allows_a_call() {
    let hosts_hold = remote_hooks::HOSTS_HOLD;
    assert!(
        !hosts_hold,
        "the owner decided: write the tests of holding on a host"
    );
    for checker in checkers() {
        for agents in HostAgents::ALL {
            assert_eq!(
                remote_hooks::check_command(&checker, agents, NO_DIRECTORY).unwrap(),
                remote_hooks::asking_check_command(&checker, agents, NO_DIRECTORY).unwrap(),
            );
        }
        let (_place, socket) = fake_mimir(says_yes_to_everything);
        let command = remote_hooks::check_command(&checker, HostAgents::Personal, NO_DIRECTORY)
            .expect("a command for the checker");
        let input = event("Bash", &json!({"command": "rm -rf build"}));
        // Whatever the shell around it is told about holding.
        for variables in [&[][..], &[("MIMIR_HOLD", "1")]] {
            let (output, _) = run_command("/bin/sh", &command, variables, Some(&socket), &input);
            asks(&output, "rm");
        }
    }
}

/// The lines [`keeps_the_line`] was told.
static TOLD: std::sync::Mutex<Vec<Value>> = std::sync::Mutex::new(Vec::new());

fn keeps_the_line(stream: UnixStream) {
    let line = read_line(&stream);
    if let Ok(line) = serde_json::from_slice(&line) {
        TOLD.lock().unwrap().push(line);
    }
    let mut stream = stream;
    let _ = stream.write_all(b"ask rm\n");
}

/// Finding M3 of the review of `bd596304..f0f1eb83`. The production change this
/// fails for: a script that asks about a call it cannot show saying nothing of
/// it, so that a text somebody else shows for that call stands alone.
#[test]
fn a_script_says_of_every_call_it_asks_about_that_it_does() {
    let long = format!("rm -rf {}", "x".repeat(70_000));
    for checker in checkers() {
        for (what, command, cwd, shows) in [
            ("as usual", "rm -rf build", "/home/dev/project", true),
            ("too large", long.as_str(), "/home/dev/project", false),
            ("a directory that is none", "rm -rf build", "project", false),
        ] {
            let input = event("Bash", &json!({"command": command}));
            let mut input: Value = serde_json::from_slice(&input).unwrap();
            input["cwd"] = json!(cwd);
            let input = serde_json::to_vec(&input).unwrap();
            let (_place, socket) = fake_mimir(keeps_the_line);
            TOLD.lock().unwrap().clear();
            let (output, _) = run_hook(&checker, Some(&socket), &input);
            assert_eq!(told(&output).expect("a decision").0, "ask", "{what}");
            let lines = TOLD.lock().unwrap().clone();
            let last = lines
                .last()
                .unwrap_or_else(|| panic!("{checker:?}, {what}: no word"));
            if shows {
                assert_eq!(last["hold"]["asks"], true, "{what}: {last}");
                assert_eq!(last["hold"]["id"], "toolu_01ABC");
            } else {
                assert_eq!(last["asked"], "too_long", "{checker:?}, {what}: {last}");
                assert_eq!(last["call"], "toolu_01ABC");
                assert!(last.get("mark").is_some());
                let read = mimir_core::guard::read_asked_line(last.to_string().as_bytes());
                assert!(read.is_some(), "the core reads it: {last}");
            }
        }
    }
}
