//! The known hosts of the Go version, taken over into Mimir's own file
//! (`docs/SPEC.md`, "Bekannte Hosts der Go-Version"): every line checked,
//! nothing overwritten, a key that clashes said and not taken.
//!
//! The keys here are made by the tests from fixed bytes: they have the
//! form of keys and belong to nobody. Every file is in a temporary
//! directory; nothing of the user's is read or written.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use mimir_core::known_hosts::{
    import_file, merge, merge_against, ImportError, Report, MAX_FILE_BYTES,
};
use mimir_core::ssh::SshClient;
use mimir_core::{Core, CoreOptions};
use mimir_proto::{ErrorCode, Request, Response};
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(20);

/// A string of the SSH wire format.
fn string(bytes: &[u8]) -> Vec<u8> {
    let mut out = u32::try_from(bytes.len()).unwrap().to_be_bytes().to_vec();
    out.extend_from_slice(bytes);
    out
}

fn blob(parts: &[Vec<u8>]) -> String {
    STANDARD.encode(parts.concat())
}

/// An Ed25519 key of 32 equal bytes.
fn ed25519(fill: u8) -> String {
    blob(&[string(b"ssh-ed25519"), string(&[fill; 32])])
}

/// An ECDSA key on nistp256.
fn ecdsa(fill: u8) -> String {
    let mut point = vec![4u8];
    point.extend_from_slice(&[fill; 64]);
    blob(&[
        string(b"ecdsa-sha2-nistp256"),
        string(b"nistp256"),
        string(&point),
    ])
}

/// An RSA key whose modulus has this many bytes.
fn rsa(bytes: usize) -> String {
    let mut modulus = vec![0u8];
    modulus.extend(std::iter::repeat_n(0xc5u8, bytes));
    blob(&[string(b"ssh-rsa"), string(&[1, 0, 1]), string(&modulus)])
}

/// A DSA key: a kind OpenSSH no longer takes.
fn dss() -> String {
    blob(&[
        string(b"ssh-dss"),
        string(&[0x81; 129]),
        string(&[0x82; 21]),
        string(&[0x83; 129]),
        string(&[0x84; 129]),
    ])
}

/// HMAC-SHA1, as OpenSSH hashes a name in a file of known hosts.
fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
    let mut block = [0u8; 64];
    block[..key.len()].copy_from_slice(key);
    let mut inner = sha1_smol::Sha1::new();
    inner.update(&block.map(|byte| byte ^ 0x36));
    inner.update(message);
    let mut outer = sha1_smol::Sha1::new();
    outer.update(&block.map(|byte| byte ^ 0x5c));
    outer.update(&inner.digest().bytes());
    outer.digest().bytes()
}

/// A name hashed the way `ssh-keygen -H` does it, under this salt.
fn hashed(name: &str, salt: u8) -> String {
    let salt = [salt; 20];
    format!(
        "|1|{}|{}",
        STANDARD.encode(salt),
        STANDARD.encode(hmac_sha1(&salt, name.as_bytes()))
    )
}

fn names(names: &[&str]) -> std::collections::BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn plain_and_hashed_lines_are_taken_and_markers_patterns_and_weak_keys_are_not() {
    let old = format!(
        "# the known hosts of the old Mimir\n\
         \n\
         build.example.org,10.0.0.5 ssh-ed25519 {ed1} dev@laptop\n\
         [10.0.0.6]:2222 ecdsa-sha2-nistp256 {ecdsa}\n\
         {hidden} ssh-ed25519 {ed4}\n\
         Old.Example.org ssh-rsa {rsa2048}\n\
         @cert-authority *.example.org ssh-ed25519 {ed5}\n\
         @revoked bad.example.org ssh-ed25519 {ed6}\n\
         *.example.org ssh-ed25519 {ed7}\n\
         weak.example.org ssh-rsa {rsa1024}\n\
         dss.example.org ssh-dss {dss}\n\
         broken.example.org ssh-ed25519 not-base64!\n\
         short.example.org ssh-ed25519\n\
         other.example.org ssh-ed25519 {ecdsa}\n",
        ed1 = ed25519(1),
        ecdsa = ecdsa(2),
        hidden = hashed("hidden.example.org", 3),
        ed4 = ed25519(4),
        rsa2048 = rsa(256),
        ed5 = ed25519(5),
        ed6 = ed25519(6),
        ed7 = ed25519(7),
        rsa1024 = rsa(128),
        dss = dss(),
    );

    let (added, report) = merge("", &old);

    assert_eq!(
        report,
        Report {
            taken: names(&[
                "10.0.0.5",
                "[10.0.0.6]:2222",
                "build.example.org",
                "old.example.org"
            ]),
            taken_hashed: 1,
            known: 0,
            conflicts: names(&[]),
            conflicts_hashed: 0,
            // @cert-authority and @revoked.
            markers: 2,
            // The pattern, RSA with 1024 bits, DSA, a key that is no
            // Base64, a line without a key, a key of another kind than
            // the line says.
            skipped: 6,
        }
    );
    // Only the checked parts are written, in the order of the file: never
    // a comment.
    assert_eq!(
        added,
        [
            format!("build.example.org,10.0.0.5 ssh-ed25519 {}", ed25519(1)),
            format!("[10.0.0.6]:2222 ecdsa-sha2-nistp256 {}", ecdsa(2)),
            format!(
                "{} ssh-ed25519 {}",
                hashed("hidden.example.org", 3),
                ed25519(4)
            ),
            format!("old.example.org ssh-rsa {}", rsa(256)),
        ]
    );
    assert!(added.iter().all(|line| !line.contains("laptop")));
}

#[test]
fn a_line_with_another_key_for_a_known_host_is_a_conflict_and_nothing_is_overwritten() {
    let own = format!("build.example.org ssh-ed25519 {}\n", ed25519(1));
    let old = format!(
        "build.example.org,new.example.org ssh-ed25519 {other}\n\
         build.example.org ecdsa-sha2-nistp256 {ecdsa}\n\
         [build.example.org]:2222 ssh-ed25519 {other}\n\
         BUILD.example.org ssh-ed25519 {same}\n",
        other = ed25519(2),
        ecdsa = ecdsa(3),
        same = ed25519(1),
    );

    let (added, report) = merge(&own, &old);

    // The same name with another key of the same kind: not taken, said.
    // Since finding M2 a key of another kind for a host Mimir's file knows
    // only with another key is not taken either: the host may have been
    // set up anew, and its old key would be trusted again.
    assert_eq!(report.conflicts, names(&["build.example.org"]));
    assert_eq!(report.conflicts_hashed, 0);
    // Another port is another host.
    assert_eq!(
        added,
        [format!(
            "[build.example.org]:2222 ssh-ed25519 {}",
            ed25519(2)
        )]
    );
    // The same name in other letters with the same key is there already.
    assert_eq!(report.known, 1);
    assert!(!report.taken.contains("new.example.org"));
}

#[test]
fn a_hashed_name_is_compared_with_the_plain_names_by_its_hash() {
    // Plain in Mimir's file, hashed in the old one.
    let own = format!("hidden.example.org ssh-ed25519 {}\n", ed25519(1));
    let old = format!(
        "{clash} ssh-ed25519 {other}\n{same} ssh-ed25519 {key}\n",
        clash = hashed("hidden.example.org", 7),
        other = ed25519(2),
        same = hashed("hidden.example.org", 8),
        key = ed25519(1),
    );
    let (added, report) = merge(&own, &old);
    assert_eq!(added, Vec::<String>::new());
    assert_eq!(report.conflicts, names(&["hidden.example.org"]));
    assert_eq!(report.known, 1);

    // Hashed in Mimir's file, plain in the old one.
    let own = format!(
        "{} ssh-ed25519 {}\n",
        hashed("hidden.example.org", 9),
        ed25519(1)
    );
    let old = format!("hidden.example.org ssh-ed25519 {}\n", ed25519(2));
    let (added, report) = merge(&own, &old);
    assert_eq!(added, Vec::<String>::new());
    assert_eq!(report.conflicts, names(&["hidden.example.org"]));

    // Two hashed names under the same salt are the same name: with
    // another key they clash, and there is no name to say.
    let own = format!(
        "{} ssh-ed25519 {}\n",
        hashed("hidden.example.org", 9),
        ed25519(1)
    );
    let old = format!(
        "{} ssh-ed25519 {}\n",
        hashed("hidden.example.org", 9),
        ed25519(2)
    );
    let (added, report) = merge(&own, &old);
    assert_eq!(added, Vec::<String>::new());
    assert_eq!(report.conflicts_hashed, 1);
    assert!(report.conflicts.is_empty());
}

#[test]
fn a_name_hashed_by_ssh_keygen_is_found_by_its_plain_name() {
    // The hash as OpenSSH itself makes it: `ssh-keygen -H` on a copy of
    // the file of the test.
    if std::process::Command::new("ssh-keygen")
        .arg("-?")
        .output()
        .is_err()
    {
        eprintln!("skipped: ssh-keygen is not installed");
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("known_hosts");
    std::fs::write(
        &file,
        format!("[10.0.0.6]:2222 ssh-ed25519 {}\n", ed25519(1)),
    )
    .unwrap();
    let made = std::process::Command::new("ssh-keygen")
        .arg("-q")
        .arg("-H")
        .arg("-f")
        .arg(&file)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let hashed_by_openssh = std::fs::read_to_string(&file).unwrap();
    assert!(hashed_by_openssh.starts_with("|1|"), "{hashed_by_openssh}");

    let own = format!("[10.0.0.6]:2222 ssh-ed25519 {}\n", ed25519(2));
    let (added, report) = merge(&own, &hashed_by_openssh);

    assert_eq!(added, Vec::<String>::new());
    assert_eq!(report.conflicts, names(&["[10.0.0.6]:2222"]));

    // The same line in the user's own file, which `ssh` hashes with
    // `HashKnownHosts yes`: the plain name of the old file is found in it.
    // With another key, a conflict.
    let old = format!("[10.0.0.6]:2222 ssh-ed25519 {}\n", ed25519(2));
    let (added, report) = merge_against("", &[&hashed_by_openssh], &old);
    assert_eq!(added, Vec::<String>::new());
    assert_eq!(report.conflicts, names(&["[10.0.0.6]:2222"]));
    // With this key, known and not written again; no false conflict.
    let old = format!("[10.0.0.6]:2222 ssh-ed25519 {}\n", ed25519(1));
    let (added, report) = merge_against("", &[&hashed_by_openssh], &old);
    assert_eq!(added, Vec::<String>::new());
    assert_eq!(report.known, 1, "{report:?}");
    assert!(report.conflicts.is_empty(), "{report:?}");
    // The same host on port 22 is another name for `ssh`: taken.
    let old = format!("10.0.0.6 ssh-ed25519 {}\n", ed25519(2));
    let (added, report) = merge_against("", &[&hashed_by_openssh], &old);
    assert_eq!(added.len(), 1, "{report:?}");
}

/// The file of the old Mimir and the place of Mimir's own file, in a
/// temporary directory.
struct Files {
    directory: tempfile::TempDir,
}

impl Files {
    fn new(old: &[u8]) -> Self {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("go_known_hosts"), old).unwrap();
        Self { directory }
    }

    fn old(&self) -> std::path::PathBuf {
        self.directory.path().join("go_known_hosts")
    }

    /// In a directory that is not there yet.
    fn own(&self) -> std::path::PathBuf {
        self.directory.path().join("data").join("known_hosts")
    }
}

fn old_file() -> String {
    format!(
        "build.example.org ssh-ed25519 {} dev@laptop\n\
         {} ssh-ed25519 {}\n\
         @revoked bad.example.org ssh-ed25519 {}\n",
        ed25519(1),
        hashed("hidden.example.org", 3),
        ed25519(4),
        ed25519(5),
    )
}

#[test]
fn taking_over_again_doubles_nothing() {
    let files = Files::new(old_file().as_bytes());

    let first = import_file(&files.old(), &files.own()).expect("taken over");
    let written = std::fs::read_to_string(files.own()).unwrap();
    let second = import_file(&files.old(), &files.own()).expect("asked again");

    assert_eq!(first.taken, names(&["build.example.org"]));
    assert_eq!(first.taken_hashed, 1);
    assert_eq!(first.markers, 1);
    assert_eq!(written.lines().count(), 2);
    assert!(second.taken.is_empty() && second.taken_hashed == 0);
    assert_eq!(second.known, 2);
    assert_eq!(std::fs::read_to_string(files.own()).unwrap(), written);
}

#[test]
fn the_file_of_the_go_version_is_only_read_and_mimirs_file_is_for_the_user_alone() {
    let old = old_file();
    let files = Files::new(old.as_bytes());

    import_file(&files.old(), &files.own()).expect("taken over");

    assert_eq!(std::fs::read_to_string(files.old()).unwrap(), old);
    let mode = std::fs::metadata(files.own()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let directory = std::fs::metadata(files.own().parent().unwrap())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(directory & 0o077, 0);
    // Nothing is left beside it.
    let beside: Vec<_> = std::fs::read_dir(files.own().parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(beside, [std::ffi::OsString::from("known_hosts")]);
}

#[test]
fn what_is_in_mimirs_file_stays_as_it_is() {
    let files = Files::new(old_file().as_bytes());
    std::fs::create_dir_all(files.own().parent().unwrap()).unwrap();
    // A line that was there, without a line break at its end.
    let there = format!("# mine\nnew.example.org ssh-ed25519 {}", ed25519(9));
    std::fs::write(files.own(), &there).unwrap();

    import_file(&files.old(), &files.own()).expect("taken over");

    let now = std::fs::read_to_string(files.own()).unwrap();
    assert!(now.starts_with(&format!("{there}\n")), "{now}");
    assert_eq!(now.lines().count(), 4);
}

#[test]
fn a_file_that_is_missing_too_large_or_no_text_is_said_and_nothing_is_written() {
    let directory = tempfile::tempdir().unwrap();
    let own = directory.path().join("data").join("known_hosts");

    let missing = directory.path().join("nothing");
    assert_eq!(import_file(&missing, &own), Err(ImportError::NoFile));

    let large = directory.path().join("large");
    std::fs::write(&large, vec![b'#'; MAX_FILE_BYTES + 1]).unwrap();
    assert_eq!(import_file(&large, &own), Err(ImportError::TooLarge));

    let binary = directory.path().join("binary");
    std::fs::write(&binary, [0xff, 0xfe, b'\n']).unwrap();
    assert_eq!(import_file(&binary, &own), Err(ImportError::NotText));

    assert!(!own.exists());
    assert!(!own.parent().unwrap().exists());
}

#[test]
fn a_file_with_nothing_to_take_writes_nothing() {
    let files = Files::new(b"# empty\n@revoked bad.example.org ssh-ed25519 AAAA\n");

    let report = import_file(&files.old(), &files.own()).expect("read");

    assert_eq!(report.markers, 1);
    assert!(!files.own().exists());
}

fn core_with(data: &Path, old: Option<&Path>, own: Option<&Path>) -> Core {
    let mut client = SshClient::for_user(data.join("control"));
    client.own_known_hosts = own.map(Path::to_owned);
    // The import asks `ssh -G` for the user's files of known hosts: here
    // never the real ones of whoever runs the tests.
    client.config = Some("/dev/null".into());
    let users = data.with_file_name("users_known_hosts");
    client.known_hosts = Some(users);
    let (core, _events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(data.to_owned()),
        go_known_hosts: old.map(Path::to_owned),
        ssh: Some(client),
        ..CoreOptions::default()
    });
    core
}

#[tokio::test]
async fn the_core_takes_over_the_known_hosts_into_its_own_file_and_says_what_it_did() {
    let files = Files::new(old_file().as_bytes());
    let data = files.directory.path().join("data");
    let core = core_with(&data, Some(&files.old()), Some(&files.own()));

    let answer = timeout(PATIENCE, core.request(Request::ImportGoKnownHosts {}))
        .await
        .unwrap();

    assert_eq!(
        answer,
        Response::KnownHostsImported {
            taken: vec!["build.example.org".to_owned()],
            taken_hashed: 1,
            known: 0,
            conflicts: Vec::new(),
            conflicts_hashed: 0,
            markers: 1,
            skipped: 0,
        }
    );
    assert_eq!(
        std::fs::read_to_string(files.own())
            .unwrap()
            .lines()
            .count(),
        2
    );
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn a_core_without_a_file_of_its_own_takes_nothing_over() {
    let files = Files::new(old_file().as_bytes());
    let data = files.directory.path().join("data");
    let core = core_with(&data, Some(&files.old()), None);

    let answer = timeout(PATIENCE, core.request(Request::ImportGoKnownHosts {}))
        .await
        .unwrap();

    assert!(
        matches!(
            answer,
            Response::Error {
                code: ErrorCode::Unavailable,
                ..
            }
        ),
        "{answer:?}"
    );
    assert!(!files.own().exists());
    timeout(PATIENCE, core.stop()).await.unwrap();
}
