//! No `ssh` that Mimir starts for a client without the agent learns the
//! user's agent from Mimir's environment (`docs/SPEC.md`, "Kein Agent ohne
//! Erlaubnis"), and no test learns it from the environment it was started
//! in (`.cargo/config.toml`).
//!
//! A test once started an `ssh` that inherited `SSH_AUTH_SOCK` and talked
//! to the user's real agent. Here a socket name is planted in the
//! environment of a child run of this test program, and a stand-in `ssh`
//! writes down what it got: nothing of it may arrive. The stand-in connects
//! to nothing, and the planted name is a path in a temporary directory
//! with nothing behind it.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use mimir_core::host::{Host, SessionSpec};
use mimir_core::pty::PtySize;
use mimir_core::ssh::{SshClient, SshHost};
use mimir_proto::ssh::{SshAuth, SshProfile, SshPurpose};

const INNER: &str = "MIMIR_TEST_PLANTED_AGENT";
const SIZE: PtySize = PtySize {
    columns: 80,
    rows: 24,
};

/// Every test program cargo starts here runs without the variables that
/// name the user's agent, and a planted one reaches no `ssh` of a client
/// without the agent.
#[test]
fn a_planted_agent_socket_reaches_no_ssh_of_a_client_without_the_agent() {
    if std::env::var_os(INNER).is_some() {
        return;
    }
    for name in ["SSH_AUTH_SOCK", "SSH_AGENT_PID"] {
        assert!(
            std::env::var_os(name).is_none(),
            "{name} reached a test: run tests through cargo (.cargo/config.toml)"
        );
    }
    let directory = tempfile::tempdir().unwrap();
    let planted = directory.path().join("planted-agent.sock");
    let ran = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "the_inner_run_with_a_planted_agent",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env(INNER, directory.path())
        .env("SSH_AUTH_SOCK", &planted)
        .env("SSH_AGENT_PID", "4242")
        .output()
        .unwrap();
    let said =
        String::from_utf8_lossy(&ran.stdout).into_owned() + &String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}");
    assert!(said.contains("inner run done"), "{said}");
}

/// The run in the child: only when the test above started it.
#[test]
fn the_inner_run_with_a_planted_agent() {
    let Some(directory) = std::env::var_os(INNER) else {
        return;
    };
    let directory = Path::new(&directory);
    let planted = std::env::var("SSH_AUTH_SOCK").expect("the planted socket");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for (agent, tmux) in [(false, false), (false, true), (true, false)] {
        let place = directory.join(format!("agent-{agent}-tmux-{tmux}"));
        std::fs::create_dir(&place).unwrap();
        std::fs::set_permissions(&place, std::fs::Permissions::from_mode(0o700)).unwrap();
        let record = place.join("record");
        let ssh = place.join("ssh");
        std::fs::write(
            &ssh,
            format!(
                "#!/bin/sh\nprintf '%s|%s|%s\\n' \"${{SSH_AUTH_SOCK-unset}}\" \
                 \"${{SSH_AGENT_PID-unset}}\" \"$*\" >> '{}'\nexit 0\n",
                record.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o700)).unwrap();
        let key = place.join("key");
        std::fs::write(&key, "not a key\n").unwrap();
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        let control = place.join("control");
        std::fs::create_dir(&control).unwrap();
        std::fs::set_permissions(&control, std::fs::Permissions::from_mode(0o700)).unwrap();
        let client = SshClient {
            program: ssh.clone(),
            config: Some("/dev/null".into()),
            known_hosts: Some(place.join("known_hosts")),
            own_known_hosts: None,
            agent,
            control_directory: control,
        };
        let profile = SshProfile {
            id: "0123456789abcdef0123456789abcdef".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 2222,
            user: "nobody".to_owned(),
            auth: SshAuth::Key,
            key_path: key.to_string_lossy().into_owned(),
            tmux,
            purpose: Some(SshPurpose::Server),
            ..SshProfile::default()
        };
        let host = SshHost::new(profile, client).expect("a good profile");
        runtime.block_on(async {
            let master = host.connect(SIZE).await;
            let _ = host.connected().await;
            let shell = host.open(SessionSpec {
                session: tmux.then(|| "planted-check".to_owned()),
                command: None,
                directory: None,
                size: SIZE,
                scrollback: 100,
                isolated: false,
            });
            let _ = host.sessions().await;
            // The terminals write their line when their `ssh` has run.
            // With tmux the client of the session is an `ssh` too, started
            // through tmux's own way (`TmuxCommand::via`).
            let complete = |seen: &[String]| {
                seen.len() >= 4 && (!tmux || seen.iter().any(|line| line.contains("planted-check")))
            };
            let until = Instant::now() + Duration::from_secs(20);
            while !complete(&lines(&record)) && Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            // Whatever else is under way writes its line too.
            tokio::time::sleep(Duration::from_millis(300)).await;
            drop(shell);
            drop(master);
        });
        let seen = lines(&record);
        assert!(seen.len() >= 4, "too few runs of ssh: {seen:?}");
        // The master, a question to it, and the shell of the pane.
        assert!(
            seen.iter().any(|line| line.contains("-O check")),
            "{seen:?}"
        );
        if tmux {
            assert!(
                seen.iter().any(|line| line.contains("planted-check")),
                "{seen:?}"
            );
        }
        for line in &seen {
            let (socket, rest) = line.split_once('|').unwrap();
            let (pid, _) = rest.split_once('|').unwrap();
            if agent {
                // The plant is real: a client that may ask the agent passes
                // it on.
                assert_eq!((socket, pid), (planted.as_str(), "4242"), "{line}");
            } else {
                assert_eq!((socket, pid), ("unset", "unset"), "{line}");
            }
        }
    }
    println!("inner run done");
}

fn lines(record: &Path) -> Vec<String> {
    std::fs::read_to_string(record)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}
