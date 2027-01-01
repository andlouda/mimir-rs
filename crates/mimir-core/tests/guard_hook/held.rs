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
