//! A host behind a chain of jump hosts (`docs/SPEC.md`, "Ketten von Jump
//! Hosts"), against servers of the test: the system's `sshd`, one for each
//! hop and one for the host, run as this user on 127.0.0.1 and free ports
//! with throwaway keys, as in `tests/ssh.rs`. Nothing of the user's own SSH
//! files is read or written. Without `sshd` the tests say so and do nothing.

use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use mimir_core::host::{Host, Session};
use mimir_core::pty::{PtyEvent, PtySize};
use mimir_core::seal::PROFILE_KIND;
use mimir_core::ssh::{SshClient, SshHost};
use mimir_core::store::Store;
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{
    ConnectFailure, HopAt, KeyToldBy, SshAuth, SshJump, SshProfile, SshPurpose,
};
use mimir_proto::{Event, Exit, Request, Response, SecretText};
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(30);
const SIZE: PtySize = PtySize {
    columns: 100,
    rows: 30,
};
const SSHD: &str = "/usr/sbin/sshd";

/// Several servers, the last one the host and the others the hops before it
/// in the order of the way, and the files of the client.
struct Way {
    directory: tempfile::TempDir,
    user: String,
    servers: Vec<(u16, Child)>,
}

impl Way {
    fn start(hops: usize) -> Option<Self> {
        if !Path::new(SSHD).exists() || Command::new("ssh-keygen").arg("-?").output().is_err() {
            eprintln!("skipped: sshd or ssh-keygen is not installed");
            return None;
        }
        let directory = tempfile::tempdir().unwrap();
        let named = Command::new("id").arg("-un").output().unwrap().stdout;
        let mut way = Self {
            directory,
            user: String::from_utf8(named).unwrap().trim().to_owned(),
            servers: Vec::new(),
        };
        way.private("control");
        for index in 0..=hops {
            way.serve(index);
        }
        way.know(None);
        Some(way)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    fn private(&self, name: &str) {
        std::fs::create_dir(self.path(name)).unwrap();
        let private = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(self.path(name), private).unwrap();
    }

    fn serve(&mut self, index: usize) {
        for key in ["host", "user"] {
            let made = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-C", "test", "-f"])
                .arg(self.path(&format!("{key}_{index}")))
                .status()
                .unwrap();
            assert!(made.success());
        }
        self.private(&format!("home_{index}"));
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let d = self.directory.path().display();
        let config = format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {d}/host_{index}\nPidFile none\n\
             AuthorizedKeysFile {d}/user_{index}.pub\nPasswordAuthentication no\n\
             KbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\nPrintMotd no\n\
             PrintLastLog no\nSetEnv HOME={d}/home_{index} PATH=/usr/local/bin:/usr/bin:/bin\n"
        );
        let file = self.path(&format!("sshd_{index}"));
        std::fs::write(&file, config).unwrap();
        let log = std::fs::File::create(self.path(&format!("log_{index}"))).unwrap();
        // A group of its own that ends after ten minutes by itself.
        let sshd = Command::new("/bin/sh")
            .arg("-c")
            .arg(format!(
                "(sleep 600; kill -TERM 0) >/dev/null 2>&1 & exec {SSHD} -D -e -f \"$0\""
            ))
            .arg(file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .process_group(0)
            .spawn()
            .unwrap();
        self.servers.push((port, sshd));
        let answers = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
        });
        assert!(answers, "sshd does not answer");
    }

    /// The client knows the key of every server; for the one at `changed`
    /// another one than it has.
    fn know(&self, changed: Option<usize>) {
        let mut known = String::new();
        for (index, (port, _)) in self.servers.iter().enumerate() {
            let key = if changed == Some(index) {
                "user"
            } else {
                "host"
            };
            let key = std::fs::read_to_string(self.path(&format!("{key}_{index}.pub"))).unwrap();
            let words: Vec<&str> = key.split_whitespace().collect();
            known += &format!("[127.0.0.1]:{port} {} {}\n", words[0], words[1]);
        }
        std::fs::write(self.path("known_hosts"), known).unwrap();
    }

    fn key(&self, index: usize) -> String {
        self.path(&format!("user_{index}")).display().to_string()
    }

    fn profile(&self) -> SshProfile {
        let last = self.servers.len() - 1;
        let hops = self.servers[..last].iter().enumerate();
        SshProfile {
            id: "0123456789abcdef0123456789abcdef".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: self.servers[last].0,
            user: self.user.clone(),
            auth: SshAuth::Key,
            key_path: self.key(last),
            jumps: hops
                .zip(1..)
                .map(|((index, (port, _)), slot)| SshJump {
                    host: "127.0.0.1".to_owned(),
                    port: *port,
                    user: String::new(),
                    auth: SshAuth::Key,
                    key_path: self.key(index),
                    slot,
                })
                .collect(),
            tmux: false,
            purpose: Some(SshPurpose::AgentHost),
            ..SshProfile::default()
        }
    }

    fn client(&self) -> SshClient {
        SshClient {
            program: "ssh".into(),
            config: Some("/dev/null".into()),
            known_hosts: Some(self.path("known_hosts")),
            own_known_hosts: None,
            agent: false,
            control_directory: self.path("control"),
        }
    }

    fn host(&self) -> SshHost {
        SshHost::new(self.profile(), self.client()).unwrap()
    }

    /// How often somebody logged in at each server.
    fn logins(&self) -> Vec<usize> {
        (0..self.servers.len())
            .map(|index| {
                let log = std::fs::read_to_string(self.path(&format!("log_{index}")));
                log.unwrap().matches("Accepted publickey").count()
            })
            .collect()
    }
}

impl Drop for Way {
    fn drop(&mut self) {
        for socket in std::fs::read_dir(self.path("control"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let _ = Command::new("ssh")
                .args(["-F", "/dev/null", "-o"])
                .arg(format!("ControlPath={}", socket.path().display()))
                .args(["-O", "exit", "--", "127.0.0.1"])
                .stderr(Stdio::null())
                .status();
        }
        for (_, sshd) in &mut self.servers {
            let _ = Command::new("kill")
                .args(["-TERM", "--", &format!("-{}", sshd.id())])
                .stderr(Stdio::null())
                .status();
            let _ = sshd.wait();
        }
    }
}

async fn to_the_end(session: &mut Session) -> (Vec<u8>, Exit) {
    let mut output = Vec::new();
    loop {
        match timeout(PATIENCE, mimir_core::pty::recv_plain(&mut session.events)).await {
            Ok(Some(PtyEvent::Output(bytes))) => output.extend_from_slice(&bytes),
            Ok(Some(PtyEvent::Exited(exit))) => return (output, exit),
            other => panic!("no end: {other:?} {}", String::from_utf8_lossy(&output)),
        }
    }
}

/// Fails if a hop were left out, passed twice or quoted wrongly for its
/// level (`ssh/chain.rs`), or if what rides on the shared connection logged
/// in by itself.
#[tokio::test]
async fn a_host_behind_no_hop_one_hop_and_three_is_reached_through_each_once() {
    for hops in [0, 1, 3] {
        let Some(way) = Way::start(hops) else {
            return;
        };
        let host = way.host();
        let mut connecting = host.connect(SIZE).await.unwrap();
        let (output, exit) = to_the_end(&mut connecting).await;
        let output = String::from_utf8_lossy(&output).into_owned();
        assert_eq!(exit, Exit::Code(0), "{hops} hops: {output}");
        assert_eq!(way.logins(), vec![1; hops + 1], "{hops} hops");

        // The side channel arrives at the host itself, over the connection
        // that stands: nobody logs in again, anywhere.
        let command = ["sh", "-c", "echo \"$HOME\""].map(str::to_owned);
        let home = host.run(&command).await.unwrap();
        assert_eq!(
            String::from_utf8_lossy(&home).trim(),
            way.path(&format!("home_{hops}")).to_string_lossy()
        );
        assert_eq!(way.logins(), vec![1; hops + 1], "{hops} hops");
        host.disconnect().await;
    }
}

/// Fails if the key of a hop were not checked like that of a direct host
/// (`jump_words_with`), or if the words on the terminal were believed about
/// a hop that comes after one that can write there (`changed_by`). Nothing
/// hands the keys over here, so only the first hop has a fingerprint.
#[tokio::test]
async fn a_changed_key_at_any_hop_ends_the_way_before_what_is_behind_it() {
    let Some(way) = Way::start(3) else {
        return;
    };
    for (changed, passed) in [(0, 0), (1, 1), (2, 3)] {
        way.know(Some(changed));
        let host = way.host();
        let mut connecting = host.connect(SIZE).await.unwrap();
        let (output, exit) = to_the_end(&mut connecting).await;
        assert_ne!(exit, Exit::Code(0));
        assert!(!host.connected().await);
        let logins = way.logins();
        assert_eq!(
            logins.iter().sum::<usize>(),
            passed,
            "{changed}: {logins:?}"
        );
        assert!(logins[changed..].iter().all(|count| *count == 0));
        let Some(ConnectFailure::HostKeyChanged {
            fingerprint,
            told_by: KeyToldBy::Terminal,
            hop,
        }) = host.connect_failure(&output, exit)
        else {
            panic!("{}", String::from_utf8_lossy(&output));
        };
        let first = HopAt {
            number: 1,
            host: "127.0.0.1".to_owned(),
        };
        assert_eq!(fingerprint.is_some(), changed == 0);
        assert_eq!(hop, (changed == 0).then_some(first));
    }
}

/// Fails if a hop changed by hand did not break the seal of the profile, or
/// if a profile whose seal cannot be checked connected before the user saw
/// the whole way (`last_ways::hops_of`, `Profiles::get`).
#[tokio::test]
async fn a_chain_without_a_seal_that_counts_is_asked_about_whole_or_refused() {
    let Some(way) = Way::start(2) else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(data.path().join("data")),
        vault: Some(data.path().join("vault")),
        ssh: Some(way.client()),
        ..CoreOptions::default()
    });
    let master = || SecretText::new("a master password of the test".to_owned());
    let set_up = Request::SetUpVault { master: master() };
    assert_eq!(core.request(set_up).await, Response::Done);
    let new = SshProfile {
        id: String::new(),
        ..way.profile()
    };
    let save = Request::SaveProfile {
        profile: Box::new(new),
    };
    let Response::ProfileSaved { profile } = core.request(save).await else {
        panic!("not saved");
    };
    let open = || Request::OpenSshPane {
        profile: profile.id.clone(),
        session: None,
        columns: 100,
        rows: 30,
        for_client: false,
        isolated: false,
    };

    // Locked: no seal can be checked, so the pane asks with every host.
    assert_eq!(core.request(Request::LockVault {}).await, Response::Done);
    let opened = core.request(open()).await;
    assert!(matches!(opened, Response::PaneOpened { .. }), "{opened:?}");
    let asked = loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::PaneUnreached { failure, .. })) => break failure,
            Ok(Some(_)) => {}
            other => panic!("nothing was asked: {other:?}"),
        }
    };
    let ConnectFailure::UnconfirmedWay { way: shown } = asked else {
        panic!("{asked:?}");
    };
    assert_eq!(shown.jumps, profile.way_hops());
    assert_eq!(shown.jumps.len(), 2);
    assert_eq!(way.logins(), [0, 0, 0]);

    // Open, with one hop changed behind Mimir's back: refused.
    let unlock = Request::UnlockVault { master: master() };
    assert_eq!(core.request(unlock).await, Response::Done);
    let mut planted = (*profile).clone();
    planted.jumps[1].port = 9;
    let store = Store::open(&data.path().join("data")).unwrap();
    store.put(PROFILE_KIND, &profile.id, &planted).unwrap();
    let refused = core.request(open()).await;
    assert!(matches!(refused, Response::Error { .. }), "{refused:?}");
    assert_eq!(way.logins(), [0, 0, 0]);
    timeout(PATIENCE, core.stop()).await.unwrap();
}
