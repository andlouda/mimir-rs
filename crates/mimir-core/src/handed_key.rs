//! The host key `ssh` was sent, handed over by `ssh` itself (finding P11
//! of the fifth review; `docs/SPEC.md`, "Seite 'Bekannte Hosts' und ein
//! geänderter Host-Schlüssel", "Woher der neue Fingerabdruck kommt").
//!
//! What `ssh` writes on the terminal about a changed key can be imitated
//! by whatever else writes there before the login: a jump host. So the
//! login gets a `KnownHostsCommand` (OpenSSH 8.5): `ssh` starts it while it
//! checks the key of the host, with the name it looks up and the key.
//!
//! - **Nothing is trusted by it.** `ssh` would take known keys from what
//!   the command prints; this one prints nothing, whatever happens.
//! - **It breaks no login.** `ssh` ends the connection if the command does
//!   not end with 0, so the command is a shell that always does, also where
//!   Mimir's program is gone ([`SCRIPT`]). Mimir's program waits at most
//!   [`PATIENCE`] for the core. An `ssh` that does not know the option gets
//!   none (`crate::ssh`, asked with `ssh -G`), nor does a login where the
//!   user's own settings name a `KnownHostsCommand`: theirs is never
//!   replaced.
//! - **Only what this `ssh` started is heard**: the token of the login in
//!   its environment, and the ancestry of the process, as for the password
//!   helper ([`crate::askpass`]), whose socket it uses.
//! - **One `ssh`, one host.** The `ssh` of the login goes to the target, and
//!   the one to each jump host is a process of its own, started by the one
//!   that goes one hop further. Each gets the option, with the same token;
//!   which of them a key comes from is told by how many processes stand
//!   between it and the `ssh` of the login, never by a name somebody could
//!   write. What the terminal says counts only as [`changed_by`] says.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use mimir_proto::ssh::KeyToldBy;
use serde::{Deserialize, Serialize};

use crate::connect_failure::ChangedKey;
use crate::known_hosts;
use crate::lineage::{self, ProcessId};

/// The variable with the path of the socket, in the environment of `ssh`.
const SOCKET_VARIABLE: &str = "MIMIR_HOST_KEY_SOCKET";
/// The variable with the one-time token, in the environment of `ssh`.
const TOKEN_VARIABLE: &str = "MIMIR_HOST_KEY_TOKEN";
/// The first argument of the program `mimir` started for this.
const HELPER_WORD: &str = "--host-key-from-ssh";
/// How long Mimir's program waits for the core before it ends: the login
/// waits for it.
const PATIENCE: Duration = Duration::from_secs(2);
/// How long the core waits to learn which `ssh` has the token.
const BIND_PATIENCE: Duration = Duration::from_secs(1);
/// The longest key that is handed on: Base64 of an RSA key of 16384 bits
/// has under 3000 characters.
const MAX_KEY: usize = 8 << 10;

/// What `/bin/sh` runs as the command. `ssh` starts it up to three times
/// for one connection; only the look at the name of the host (`HOSTNAME`)
/// is handed on. No `%` and no `${`: `ssh` would read them.
const SCRIPT: &str = "[ \"$1\" = HOSTNAME ] && \"$0\" --host-key-from-ssh \"$2\" \"$3\" \"$4\" \
                      </dev/null >/dev/null 2>&1; exit 0";

/// The value of `KnownHostsCommand` for this program. `ssh` takes the line
/// apart at blanks and quotes and fills in the tokens word by word after
/// that, so nothing of a host reaches the shell but as a word. `None` for
/// a path `ssh` would not read as it is.
fn command(program: &Path) -> Option<String> {
    crate::ssh_keys::is_safe_for_ssh(program)
        .then(|| program.to_str())
        .flatten()
        .map(|program| format!("/bin/sh -c '{SCRIPT}' {program} %I %H %t %K"))
}

/// One login whose `ssh` hands over the key it is sent.
#[derive(Default)]
pub(crate) struct Watch {
    /// The `ssh` that has the token. Only what descends from it is heard.
    ssh: OnceLock<ProcessId>,
    /// For each `ssh` of the way that handed over a key, by how far it is
    /// from the one of the login (0 is that one, which goes to the target;
    /// 1 goes to the last jump host): the first name it looked up, with the
    /// fingerprint of the key.
    handed: Mutex<Vec<(usize, ChangedKey)>>,
}

impl Watch {
    /// The key of the furthest host the way reached. A host is reached only
    /// once every one before it was let through, so a key that stopped the
    /// login is this one.
    fn handed(&self) -> Option<(usize, ChangedKey)> {
        self.handed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .min_by_key(|(away, _)| *away)
            .cloned()
    }
}

/// How many `ssh` stand between the one of the login and the one that
/// handed over a key, from the ancestry of Mimir's program: the shell of
/// the command started it, and `ssh` started that shell.
fn away_of(program: &[ProcessId], login: ProcessId) -> Option<usize> {
    let steps = program.iter().position(|process| *process == login)?;
    Some(steps.saturating_sub(2))
}

/// The logins under way that hand over their key, by their token.
#[derive(Default)]
pub(crate) struct Watches(Mutex<HashMap<String, Arc<Watch>>>);

impl Watches {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Arc<Watch>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Where a key is handed over: the socket of the password helper and the
/// program `ssh` starts. It does not keep that socket served.
#[derive(Clone)]
pub(crate) struct KeyPlace {
    watches: Arc<Watches>,
    socket: PathBuf,
    program: PathBuf,
}

impl KeyPlace {
    pub(crate) fn new(watches: Arc<Watches>, socket: &Path, program: &Path) -> Self {
        Self {
            watches,
            socket: socket.to_owned(),
            program: program.to_owned(),
        }
    }

    /// A ticket for one login. `None` without the random source of the
    /// system, or where `ssh` cannot be told the path of the program.
    pub(crate) fn issue(&self) -> Option<KeyTicket> {
        let command = command(&self.program)?;
        let token = crate::askpass::new_token()?;
        let watch = Arc::new(Watch::default());
        self.watches
            .lock()
            .insert(token.clone(), Arc::clone(&watch));
        Some(KeyTicket {
            token,
            command,
            watch,
            watches: Arc::clone(&self.watches),
            socket: self.socket.clone(),
        })
    }
}

/// The token of one login. It is good for nothing once this is dropped;
/// what was handed over stays in the [`Watch`].
pub(crate) struct KeyTicket {
    token: String,
    command: String,
    watch: Arc<Watch>,
    watches: Arc<Watches>,
    socket: PathBuf,
}

impl KeyTicket {
    /// The value of `KnownHostsCommand` for the `ssh` of the login.
    pub(crate) fn command(&self) -> &str {
        &self.command
    }

    /// What goes into the environment of that `ssh`.
    pub(crate) fn environment(&self) -> [(&'static str, OsString); 2] {
        [
            (SOCKET_VARIABLE, self.socket.clone().into_os_string()),
            (TOKEN_VARIABLE, OsString::from(&self.token)),
        ]
    }

    /// Names the `ssh` that got the token, once it runs.
    pub(crate) fn bind(&self, ssh: u32) {
        if let Some(ssh) = ProcessId::of(ssh) {
            let _ = self.watch.ssh.set(ssh);
        }
    }

    pub(crate) fn watch(&self) -> Arc<Watch> {
        Arc::clone(&self.watch)
    }
}

impl Drop for KeyTicket {
    fn drop(&mut self) {
        self.watches.lock().remove(&self.token);
    }
}

/// The line of Mimir's program on the socket.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyLine<'a> {
    token: std::borrow::Cow<'a, str>,
    name: std::borrow::Cow<'a, str>,
    host_key: std::borrow::Cow<'a, str>,
}

/// Takes a line of the socket that is no question for a secret. Anything
/// that is not whole, not of a login under way or not of its `ssh` is
/// dropped without a word: nothing depends on it but which fingerprint is
/// shown.
pub(crate) async fn take(line: &[u8], sender: ProcessId, watches: &Watches) {
    let Ok(line) = serde_json::from_slice::<KeyLine<'_>>(line) else {
        return;
    };
    let watch = watches.lock().get(&*line.token).cloned();
    let Some(watch) = watch else {
        return;
    };
    let (Some(name), Some(fingerprint)) = (
        known_hosts::known_name(&line.name),
        known_hosts::fingerprint_of(&line.host_key),
    ) else {
        return;
    };
    let until = tokio::time::Instant::now() + BIND_PATIENCE;
    let ssh = loop {
        match watch.ssh.get().copied() {
            Some(ssh) => break ssh,
            None if tokio::time::Instant::now() < until => {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            None => return,
        }
    };
    let away = tokio::task::spawn_blocking(move || {
        let ancestry = lineage::ancestry(sender, lineage::seen_in_proc)?;
        let away = away_of(&ancestry, ssh)?;
        // Behind the program and the shell of its command stands one `ssh`
        // for each step, and nothing else: a shell between two of them
        // would name the key of one jump host as that of another (review of
        // the patch for chains, S3).
        let between = ancestry.get(2..away.checked_add(2)?)?;
        lineage::each_runs_as(between, ssh).then_some(away)
    })
    .await
    .unwrap_or(None);
    let Some(away) = away else {
        return;
    };
    // The first look is at the name with its port. Where nothing is known
    // for that, `ssh` looks at the bare name as well.
    let mut handed = watch.handed.lock().unwrap_or_else(PoisonError::into_inner);
    if handed.iter().all(|(known, _)| *known != away) {
        let key = ChangedKey {
            name,
            fingerprint,
            told_by: KeyToldBy::Handed,
        };
        handed.push((away, key));
    }
}

/// If `ssh` started this process to hand over a key (the token is in its
/// environment and the first argument says so), does that and says `true`:
/// the process does nothing else then and ends with 0. It holds no secret
/// and prints nothing.
pub fn helper_if_asked() -> bool {
    let mut words = std::env::args_os().skip(1);
    if words.next().as_deref() != Some(OsStr::new(HELPER_WORD)) {
        return false;
    }
    let (Some(token), Some(socket)) = (
        std::env::var_os(TOKEN_VARIABLE),
        std::env::var_os(SOCKET_VARIABLE),
    ) else {
        return false;
    };
    let words: Vec<String> = words.filter_map(|word| word.into_string().ok()).collect();
    if let (Some(token), [name, kind, key]) = (token.to_str(), words.as_slice()) {
        // The key inside a certificate is not what the known hosts hold.
        if !kind.contains("-cert-") {
            tell_core(PathBuf::from(socket), token, name, key, PATIENCE);
        }
    }
    true
}

/// Hands the key over and waits until the core has taken it, at most
/// `patience`: the core looks at this process, which has to run until then.
fn tell_core(socket: PathBuf, token: &str, name: &str, key: &str, patience: Duration) {
    if key.len() > MAX_KEY {
        return;
    }
    let line = KeyLine {
        token: token.into(),
        name: name.into(),
        host_key: key.into(),
    };
    let Ok(mut line) = serde_json::to_vec(&line) else {
        return;
    };
    line.push(b'\n');
    // On a thread of its own: connecting has no time limit.
    let (done, taken) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Ok(mut stream) = std::os::unix::net::UnixStream::connect(socket) {
            if stream.write_all(&line).is_ok() {
                let _ = stream.read_to_end(&mut Vec::new());
            }
        }
        let _ = done.send(());
    });
    let _ = taken.recv_timeout(patience);
}

/// What the user's settings make of the way of a login, from `ssh -G`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Way {
    /// The target as `ssh` looks it up; `None` if that is not known.
    target: Option<String>,
    /// Something else than the target can write on the terminal before the
    /// login: a jump host, or a program that makes the connection.
    through_another: bool,
    /// The user's settings name a `KnownHostsCommand`, or could not be
    /// read.
    pub(crate) has_own_command: bool,
    /// The jump hosts of the profile as `ssh` looks them up, in the order
    /// of the way; `None` for one that is not known.
    hops: Vec<Option<String>>,
}

impl Way {
    /// Without a dump the worst is taken for granted.
    pub(crate) fn of(dump: Option<&str>) -> Self {
        let Some(dump) = dump else {
            return Self {
                target: None,
                through_another: true,
                has_own_command: true,
                hops: Vec::new(),
            };
        };
        let set = |name: &str| {
            dump.lines()
                .filter_map(|line| line.split_once(' '))
                .any(|(key, value)| key == name && !matches!(value.trim(), "" | "none"))
        };
        Self {
            target: known_hosts::lookup_name(dump),
            through_another: set("proxycommand") || set("proxyjump"),
            has_own_command: set("knownhostscommand"),
            hops: Vec::new(),
        }
    }

    /// The same way, with what `ssh -G` says for each jump host on it.
    pub(crate) fn through(self, hops: &[Option<String>]) -> Self {
        Self {
            hops: hops
                .iter()
                .map(|dump| known_hosts::lookup_name(dump.as_deref()?))
                .collect(),
            ..self
        }
    }
}

/// One attempt at a login: its way, and what its `ssh` handed over.
pub(crate) struct Attempt {
    pub(crate) way: Way,
    pub(crate) watch: Option<Arc<Watch>>,
}

impl Attempt {
    /// Which host sent which key, where the terminal says that one changed
    /// (`said`, if both could be read there), and the number of the jump
    /// host it is, counted from 1; `None` beside the key for the target.
    pub(crate) fn changed(&self, said: Option<ChangedKey>) -> Option<(ChangedKey, Option<usize>)> {
        let handed = self.watch.as_ref().and_then(|watch| watch.handed());
        changed_on_the_way(said, handed, &self.way)
    }

    /// Whether the terminal may be believed about a key nothing else is
    /// known of.
    pub(crate) fn is_direct(&self) -> bool {
        !self.way.through_another
    }
}

/// [`changed_by`] for a way with jump hosts, with which of them it is.
///
/// A key that the `ssh` to a jump host handed over counts if the words on
/// the terminal are about that very host. If they are about another one, the
/// two do not fit: a host that was already passed may have written them, and
/// neither is shown.
fn changed_on_the_way(
    said: Option<ChangedKey>,
    handed: Option<(usize, ChangedKey)>,
    way: &Way,
) -> Option<(ChangedKey, Option<usize>)> {
    let handed = match handed {
        Some((away, key)) if away > 0 => {
            // The last jump host is one away from the login.
            let number = (way.hops.len() + 1)
                .checked_sub(away)
                .filter(|number| *number > 0)?;
            let fits = said.is_none_or(|said| said.name == key.name);
            return fits.then_some((key, Some(number)));
        }
        handed => handed.map(|(_, key)| key),
    };
    let changed = changed_by(said, handed, way)?;
    let of_a_hop =
        changed.told_by == KeyToldBy::Terminal && way.target.as_ref() != Some(&changed.name);
    let number = way
        .hops
        .iter()
        .position(|hop| hop.as_ref() == Some(&changed.name))
        .filter(|_| of_a_hop)
        .map(|at| at + 1);
    Some((changed, number))
}

/// The key that counts as the changed one:
///
/// - The one `ssh` handed over, whatever the terminal says. The `ssh` of
///   the login gets a key only from the target, over a way that stands.
/// - Without it the words on the terminal, on a direct way: before the
///   login only `ssh` and the target write there, and `ssh` has the last
///   word.
/// - Through a jump host the terminal is believed about the jump host
///   alone: that one is checked before it can write anything, and could
///   only lie about itself. A block that names the target proves nothing.
/// - Through several of them it is believed about the first alone, for the
///   same reason: each of the others comes after one that could have
///   written the words.
fn changed_by(
    said: Option<ChangedKey>,
    handed: Option<ChangedKey>,
    way: &Way,
) -> Option<ChangedKey> {
    if handed.is_some() {
        return handed;
    }
    let said = said?;
    let believed = match &way.target {
        _ if !way.through_another => true,
        _ if way.hops.len() > 1 => way.hops[0].as_ref() == Some(&said.name),
        Some(target) => said.name != *target,
        None => false,
    };
    believed.then_some(said)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use mimir_proto::ssh::HostKeyFingerprint;

    /// A key made of this byte, in Base64. It belongs to nobody.
    fn key(byte: u8) -> String {
        let mut key = Vec::new();
        for part in [b"ssh-ed25519".as_slice(), &[byte; 32]] {
            key.extend_from_slice(&u32::try_from(part.len()).unwrap().to_be_bytes());
            key.extend_from_slice(part);
        }
        base64::engine::general_purpose::STANDARD.encode(key)
    }

    fn print(byte: u8) -> HostKeyFingerprint {
        known_hosts::fingerprint_of(&key(byte)).unwrap()
    }

    fn told(name: &str, byte: u8, told_by: KeyToldBy) -> ChangedKey {
        ChangedKey {
            name: name.to_owned(),
            fingerprint: print(byte),
            told_by,
        }
    }

    /// Finding P11: a jump host writes a block of `ssh` about the target.
    /// Before, the fingerprint in it was shown and could be typed.
    #[test]
    fn a_block_about_the_target_counts_only_where_nobody_else_could_write_it() {
        let said = |name: &str| Some(told(name, 1, KeyToldBy::Terminal));
        let handed = || Some(told("target.example", 2, KeyToldBy::Handed));
        let direct = Way::of(Some(
            "hostname target.example\nport 22\nproxycommand none\n",
        ));
        let jump = Way::of(Some(
            "hostname target.example\nport 22\nproxycommand 'ssh' '-W'\n",
        ));
        let of_the_settings = Way::of(Some("hostname target.example\nport 22\nproxyjump b\n"));
        let unread = Way::of(None);

        // What ssh handed over goes before every word.
        for way in [&direct, &jump, &of_the_settings, &unread] {
            assert_eq!(changed_by(said("target.example"), handed(), way), handed());
            assert_eq!(changed_by(said("jump.example"), handed(), way), handed());
            assert_eq!(changed_by(None, handed(), way), handed());
            assert_eq!(changed_by(None, None, way), None);
        }
        let by_the_terminal = said("target.example");
        assert_eq!(
            changed_by(by_the_terminal.clone(), None, &direct),
            by_the_terminal
        );
        for way in [&jump, &of_the_settings, &unread] {
            assert_eq!(changed_by(said("target.example"), None, way), None);
        }
        // The jump host's own changed key, said by the ssh that goes there.
        for way in [&jump, &of_the_settings] {
            assert_eq!(
                changed_by(said("jump.example"), None, way),
                said("jump.example")
            );
        }
        assert_eq!(changed_by(said("jump.example"), None, &unread), None);
    }

    /// Chains of jump hosts: fails if a key were taken for that of another
    /// hop than the one whose `ssh` handed it over (`away_of`,
    /// `changed_on_the_way`), or if the terminal were believed about a hop
    /// that comes after one that can write there (`changed_by`).
    #[test]
    fn on_a_chain_a_key_belongs_to_the_hop_whose_ssh_handed_it_over() {
        let hop = |name: &str| Some(format!("hostname {name}\nport 22\n"));
        let way = Way::of(Some(
            "hostname target.example\nport 22\nproxycommand 'ssh' '-W'\n",
        ))
        .through(&[hop("one.example"), hop("two.example"), hop("three.example")]);
        let said = |name: &str| Some(told(name, 1, KeyToldBy::Terminal));
        let handed = |away, name: &str| Some((away, told(name, 2, KeyToldBy::Handed)));
        let key = |name: &str| told(name, 2, KeyToldBy::Handed);

        for (away, name, number) in [
            (3, "one.example", 1),
            (2, "two.example", 2),
            (1, "three.example", 3),
        ] {
            assert_eq!(
                changed_on_the_way(said(name), handed(away, name), &way),
                Some((key(name), Some(number))),
                "{name}"
            );
        }
        assert_eq!(
            changed_on_the_way(said("one.example"), handed(0, "target.example"), &way),
            Some((key("target.example"), None))
        );
        // Words about another host than the one that was reached.
        for name in ["one.example", "three.example", "target.example"] {
            assert_eq!(
                changed_on_the_way(said(name), handed(2, "two.example"), &way),
                None,
                "{name}"
            );
        }
        // More processes between them than there are jump hosts.
        assert_eq!(
            changed_on_the_way(said("one.example"), handed(4, "one.example"), &way),
            None
        );
        // Nothing handed over: only the first hop is checked before
        // anybody else can write.
        assert_eq!(
            changed_on_the_way(said("one.example"), None, &way),
            Some((told("one.example", 1, KeyToldBy::Terminal), Some(1)))
        );
        for name in ["two.example", "three.example", "target.example"] {
            assert_eq!(changed_on_the_way(said(name), None, &way), None, "{name}");
        }
    }

    #[test]
    fn which_ssh_hands_over_a_key_is_told_by_the_processes_between() {
        let process = |number| ProcessId::made(number, 1);
        // The program, the shell of the command, then the `ssh` of the way
        // up to the one of the login.
        let chain: Vec<ProcessId> = [90, 80, 70, 60, 50, 1].map(process).to_vec();
        assert_eq!(away_of(&chain, process(70)), Some(0));
        assert_eq!(away_of(&chain, process(60)), Some(1));
        assert_eq!(away_of(&chain, process(50)), Some(2));
        assert_eq!(away_of(&chain, process(40)), None);
    }

    #[test]
    fn a_command_of_the_user_is_seen_and_unread_settings_count_as_one() {
        assert!(Way::of(Some("port 22\nknownhostscommand /k/keys %H\n")).has_own_command);
        assert!(!Way::of(Some("port 22\nknownhostscommand none\n")).has_own_command);
        assert!(!Way::of(Some("port 22\n")).has_own_command);
        assert!(Way::of(None).has_own_command);
    }

    #[test]
    fn the_command_names_the_program_and_the_tokens_as_words_of_their_own() {
        let line = command(Path::new("/opt/mimir/bin/mimir")).unwrap();
        assert!(line.starts_with("/bin/sh -c '[ \"$1\" = HOSTNAME ] && "));
        assert!(line.ends_with("; exit 0' /opt/mimir/bin/mimir %I %H %t %K"));
        assert!(SCRIPT.contains(HELPER_WORD));
        for read_by_ssh in ["%", "${", "'", "\\", "#"] {
            assert!(!SCRIPT.contains(read_by_ssh), "{read_by_ssh}");
        }
        for path in ["mimir", "/opt/my files/mimir", "/opt/%h/mimir", "/o'/mimir"] {
            assert_eq!(command(Path::new(path)), None, "{path}");
        }
    }

    /// `ssh` ends the connection if the command does not end with 0, and
    /// takes what it prints for known keys.
    #[test]
    fn the_command_ends_well_and_prints_nothing_whatever_the_program_does() {
        let directory = tempfile::tempdir().unwrap();
        let said = directory.path().join("said");
        // `$0` is started as a program, so the stand-in has to be one.
        let program = directory.path().join("program");
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\necho \"$*\" >>'{}'\necho planted\necho planted >&2\nexit 7\n",
                said.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let gone = directory.path().join("gone");
        for program in [&program, &gone] {
            for why in ["ORDER", "HOSTNAME", "ADDRESS"] {
                let ran = std::process::Command::new("/bin/sh")
                    .args(["-c", SCRIPT])
                    .arg(program)
                    .args([why, "[h]:2222", "ssh-ed25519", "AAAA"])
                    .output()
                    .unwrap();
                assert!(ran.status.success(), "{why}");
                assert!(ran.stdout.is_empty() && ran.stderr.is_empty(), "{why}");
            }
        }
        assert_eq!(
            std::fs::read_to_string(&said).unwrap(),
            format!("{HELPER_WORD} [h]:2222 ssh-ed25519 AAAA\n")
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_the_ssh_with_the_token_hands_over_a_key_and_its_first_one_counts() {
        let directory = tempfile::tempdir().unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            let private = std::fs::Permissions::from_mode(0o700);
            std::fs::set_permissions(directory.path(), private).unwrap();
        }
        let socket = directory.path().join("askpass.sock");
        let listener = crate::askpass::AskpassListener::bind(
            &socket,
            &directory.path().join("audit"),
            Path::new("/bin/false"),
        )
        .unwrap();
        let (events, _heard) = tokio::sync::mpsc::channel(8);
        let server = crate::askpass::start(listener, None, events);
        let tell = |token: String, name: &'static str, key: String| {
            let socket = socket.clone();
            tokio::task::spawn_blocking(move || {
                tell_core(socket, &token, name, &key, Duration::from_secs(20));
            })
        };

        // This process stands in for the program and for the `ssh`.
        let ticket = server.key_place().issue().expect("a ticket");
        ticket.bind(std::process::id());
        let watch = ticket.watch();
        tell("0".repeat(64), "target.example", key(1))
            .await
            .unwrap();
        tell(ticket.token.clone(), "target.example", "no key".to_owned())
            .await
            .unwrap();
        assert_eq!(watch.handed(), None);
        tell(ticket.token.clone(), "[target.example]:2222", key(2))
            .await
            .unwrap();
        tell(ticket.token.clone(), "target.example", key(3))
            .await
            .unwrap();
        let first = told("[target.example]:2222", 2, KeyToldBy::Handed);
        assert_eq!(watch.handed(), Some((0, first.clone())));
        // The token goes with the ticket; what was handed over stays.
        let token = ticket.token.clone();
        drop(ticket);
        assert!(server.key_place().watches.lock().get(&token).is_none());
        assert_eq!(watch.handed(), Some((0, first)));

        // A process that read the token but is no child of that `ssh`.
        let mut other = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let ticket = server.key_place().issue().expect("a ticket");
        ticket.bind(other.id());
        tell(ticket.token.clone(), "target.example", key(4))
            .await
            .unwrap();
        assert_eq!(ticket.watch().handed(), None);
        other.kill().unwrap();
        other.wait().unwrap();
    }
}
