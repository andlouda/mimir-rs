//! The private directory for the handle of a login.

use super::*;

/// Finding M11: a second Mimir that starts must not take the files of a
/// login of the first one for left behind.
#[test]
fn a_second_run_removes_nothing_while_the_first_one_uses_the_directory() {
    let place = tempfile::tempdir().unwrap();
    let path = place.path().join("run").join("ssh-keys");
    mimir_testkit::private::create_dir_all(&path.join("0123"));

    let first = RuntimeDir::for_run(&path).unwrap();
    assert!(is_empty(&path), "what an earlier run left goes");
    let login = first.fresh().unwrap();
    std::fs::write(login.path().join("id_ed25519_sk"), b"x").unwrap();

    let second = RuntimeDir::for_run(&path).unwrap();
    assert!(login.path().join("id_ed25519_sk").exists());
    assert_eq!(second.clear_leftovers().unwrap(), 0);
    let other_login = second.fresh().unwrap();

    // The first run ends, by a crash: nothing of it is removed. The second
    // one goes on, and a third that starts beside it leaves both alone.
    std::mem::forget(login);
    drop(first);
    let third = RuntimeDir::for_run(&path).unwrap();
    assert!(other_login.path().exists());

    // Once nobody uses the directory, what is left there goes.
    drop((second, third));
    std::mem::forget(other_login);
    // "Nobody" is true a moment later: another test of this program may just
    // be starting `ssh-keygen`, and until its child has called `exec` it
    // holds the descriptors of this process, the lock with them.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let _next = RuntimeDir::for_run(&path).unwrap();
        if is_empty(&path) {
            break;
        }
        assert!(std::time::Instant::now() < until, "what was left stays");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn a_path_ssh_would_change_is_refused() {
    let place = tempfile::tempdir().unwrap();
    for bad in ["with space", "per%cent", "dollar$x", "tilde~"] {
        let path = place.path().join(bad);
        assert!(!is_safe_for_ssh(&path));
        assert!(matches!(RuntimeDir::open(&path), Err(KeyError::UnsafePath)));
    }
    assert!(!is_safe_for_ssh(Path::new("relative/path")));
    assert!(is_safe_for_ssh(Path::new(
        "/run/user/1000/mimir-rs/ssh-keys/ab_c-1.d"
    )));
    // A link in the place of the directory is not taken.
    let target = place.path().join("elsewhere");
    std::fs::create_dir(&target).unwrap();
    let link = place.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(matches!(RuntimeDir::open(&link), Err(KeyError::NotPrivate)));
}

#[test]
fn the_runtime_directory_is_found_below_xdg_runtime_dir() {
    let found =
        runtime_path(|name| (name == "XDG_RUNTIME_DIR").then(|| "/run/user/1000".to_owned()));
    assert_eq!(
        found,
        Some(PathBuf::from("/run/user/1000/mimir-rs/ssh-keys"))
    );
    assert_eq!(runtime_path(|_| Some("relative".to_owned())), None);
    assert_eq!(runtime_path(|_| None), None);
}

#[test]
fn the_handle_of_a_login_is_a_private_file_that_goes() {
    let place = tempfile::tempdir().unwrap();
    let runtime = runtime(place.path());
    let handle =
        HandleFile::write(&runtime, &Secret::new(FAKE_HANDLE.as_bytes().to_vec())).unwrap();
    let file = handle.path().to_owned();
    let directory = handle.directory().to_owned();
    assert_eq!(std::fs::read(&file).unwrap(), FAKE_HANDLE.as_bytes());
    assert_eq!(std::fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(&directory).unwrap().mode() & 0o777, 0o700);
    assert_eq!(directory.parent().unwrap(), runtime.path());
    assert_eq!(
        handle.ssh_arguments(),
        [
            "-o",
            "IdentitiesOnly=yes",
            "-o",
            "IdentityAgent=none",
            "-i",
            file.to_str().unwrap(),
            // This key alone (docs/SPEC.md, "Nur der gewählte Schlüssel").
            "-o",
            "PreferredAuthentications=publickey",
            "-o",
            "PasswordAuthentication=no",
            "-o",
            "KbdInteractiveAuthentication=no",
            "-o",
            "PKCS11Provider=none",
        ]
        .map(std::ffi::OsString::from)
    );
    handle.remove();
    assert!(!file.exists());
    assert!(!directory.exists());
    // Only a handle goes into such a file.
    assert!(matches!(
        HandleFile::write(&runtime, &Secret::new(b"anything else".to_vec())),
        Err(KeyError::Damaged)
    ));
    assert!(is_empty(runtime.path()));
}

/// The review of 25 December 2026: in a login without a runtime directory of
/// the system Mimir's lies below `/tmp`, often a disk. No handle is written
/// there, neither for a login nor by `ssh-keygen`; a key of the vault, of
/// which only the public part lies there, works.
///
/// Fails if `HandleFile::write` or `HardwareKeygen::prepare` takes
/// `RuntimeDir::fresh` for `RuntimeDir::fresh_for_handle`.
#[test]
fn no_handle_is_written_below_the_fallback_directory() {
    let base = tempfile::tempdir().unwrap();
    let user = std::fs::metadata(base.path()).unwrap().uid();
    let fallback = base.path().join(format!("mimir-rs-{user}"));
    let path = fallback.join("mimir-rs").join("ssh-keys");
    let runtime = RuntimeDir::open_with(&path, base.path()).unwrap();
    let handle = Secret::new(FAKE_HANDLE.as_bytes().to_vec());
    assert!(matches!(
        HandleFile::write(&runtime, &handle),
        Err(KeyError::HandleOnDisk)
    ));
    assert!(matches!(
        HardwareKeygen::prepare(&runtime, "stick", true),
        Err(KeyError::HandleOnDisk)
    ));
    assert!(is_empty(runtime.path()), "nothing was made");
    assert!(runtime.fresh().is_ok());
    // A directory beside it is none, also with a name that begins so.
    let beside = base.path().join(format!("mimir-rs-{user}0")).join("keys");
    let runtime = RuntimeDir::open_with(&beside, base.path()).unwrap();
    assert!(HandleFile::write(&runtime, &handle).is_ok());
}

// Agent forwarding in the user's configuration.

#[test]
fn only_forwardagent_no_counts_as_no_forwarding() {
    assert!(!config_forwards_agent(
        "user me\nforwardagent no\nport 22\n"
    ));
    assert!(config_forwards_agent("user me\nforwardagent yes\n"));
    assert!(config_forwards_agent(
        "forwardagent /run/user/1000/other.sock\n"
    ));
    assert!(config_forwards_agent("forwardagent $SSH_AUTH_SOCK\n"));
    // Nothing said, or said twice: not known, so not taken as no.
    assert!(config_forwards_agent("user me\nport 22\n"));
    assert!(config_forwards_agent(""));
    assert!(config_forwards_agent("forwardagent no\nforwardagent yes\n"));
}
