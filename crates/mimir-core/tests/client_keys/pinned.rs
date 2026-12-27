//! The program that says the key: what the system names is held against the
//! one the user pinned the client to.

use std::process::{Child, Command, Stdio};

use super::*;

/// A process that runs `program`, until it is dropped.
struct Running(Child);

impl Running {
    fn shell() -> Self {
        let child = Command::new("/bin/sh")
            .args(["-c", "read -r rest"])
            .stdin(Stdio::piped())
            .spawn()
            .expect("a shell");
        Self(child)
    }

    fn peer(&self) -> Peer {
        Peer::of_number(self.0.id()).expect("it runs")
    }

    fn program(&self) -> String {
        let link = format!("/proc/{}/exe", self.0.id());
        let program = std::fs::read_link(link).unwrap();
        program.to_str().unwrap().to_owned()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Fails if a pinned client is let in from another program or from one that
/// cannot be proven, or if the log does not tell that from a wrong key.
#[tokio::test]
async fn a_pinned_client_is_let_in_from_its_program_alone() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Read);
    let key = made.key.for_hello();
    let shell = Running::shell();
    setup
        .hello_of(1, Some(&key), Some(shell.peer()), "x")
        .expect("not pinned yet");
    let program = shell.program();
    assert_eq!(setup.gate.ai_clients()[0].spoke, Some(program.clone()));
    // Another connection of the same client, from who knows where.
    setup.enters(2, &made);
    let pin = |program: Option<&str>| UserChange::ClientPinned {
        client: made.id.clone(),
        program: program.map(str::to_owned),
    };

    assert!(setup.does(pin(Some(&program))));

    assert_eq!(setup.last().tool, "ai_client_pinned");
    assert_eq!(setup.code_of(1, Tool::ListPanes {}).await, None);
    assert_eq!(
        setup.code_of(2, Tool::ListPanes {}).await,
        Some(RefusalCode::Key),
        "it is not proven to be that program"
    );
    assert!(setup
        .hello_of(3, Some(&key), Some(shell.peer()), "x")
        .is_ok());
    // This process is another program than the shell; and one that has ended
    // is none.
    let mut ended = Running::shell();
    let gone = ended.peer();
    let _ = ended.0.kill();
    let _ = ended.0.wait();
    let me = Peer::of_number(std::process::id());
    let mut said = Vec::new();
    for peer in [me, Some(gone), None] {
        let answer = setup.hello_of(4, Some(&key), peer, "x").unwrap_err();
        assert_eq!(code(&answer), Some(RefusalCode::Key));
        let entry = setup.last();
        assert_eq!(entry.tool, "hello_wrong_program");
        assert_eq!(entry.client, "laptop");
        said.push(answer);
    }
    // To the one who knocks it reads like a wrong key.
    said.push(setup.hello(5, Some(&other_key())).unwrap_err());
    assert!(said.windows(2).all(|pair| pair[0] == pair[1]));

    // Another program in the place of the first is no pin, and letting go
    // needs its ticket.
    assert!(!setup.does(pin(Some("/usr/bin/other"))));
    assert!(!setup.does(pin(None)));
    assert_eq!(setup.gate.ai_clients()[0].program, Some(program));
    setup.confirmed(
        1,
        Widening::ClientUnpinned {
            client: made.id.clone(),
        },
    );
    let begun = setup
        .gate
        .begin_ticketed(pin(None), setup.gate.clicked())
        .expect("confirmed");
    assert!(setup.gate.finish(begun));
    setup.enters(6, &made);
}

/// `mimir mcp` is this very program: what counts is who started it. Here
/// this test program stands for it.
#[test]
fn for_mimirs_own_adapter_the_program_that_started_it_counts() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Read);
    let me = Peer::of_number(std::process::id());
    setup
        .hello_of(1, Some(&made.key.for_hello()), me, "x")
        .unwrap();
    let own = std::env::current_exe().unwrap();
    let spoke = setup.gate.ai_clients()[0].spoke.clone();
    let above = std::os::unix::process::parent_id();
    let above = std::fs::read_link(format!("/proc/{above}/exe")).unwrap();
    assert_eq!(spoke.as_deref(), above.to_str());
    assert_ne!(spoke.as_deref(), own.to_str());
}
