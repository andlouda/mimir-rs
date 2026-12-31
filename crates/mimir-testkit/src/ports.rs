//! A TCP port of this machine that no other test has, held for as long as
//! it is used.
//!
//! The tests used to bind `127.0.0.1:0`, read the port and let it go
//! again. Between that and the `bind` of the program the port was meant
//! for, another test's `bind(:0)` could get the same port (finding TQ-6):
//! the throwaway `sshd` of one test died with "Address already in use" in
//! a log nobody read, and the test talked to the server of another.
//!
//! A port from here is a [`Lease`]: a file lock on the port's number,
//! held until the lease is dropped. Every test program of every checkout
//! of this user asks the same files, so no two tests hold one port,
//! whether they are threads of one program or programs side by side; a
//! lease of a program that died is free again by itself. The ports come
//! from below the range the system takes the ports for `:0` from
//! (`ip_local_port_range`, 32768 and up by default), so no `bind(:0)` of
//! anybody takes one either.
//!
//! What a lease cannot rule out is a program that is no test and listens
//! on the port already or a moment later. The first is looked at here; the
//! second is why [`crate::sshd::start`] proves that the server that
//! answers is its own, and takes another port if it is not.

use std::fs::{File, OpenOptions, TryLockError};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, Ordering};

/// The first port that is given out.
const FIRST: u16 = 28_000;
/// How many there are: up to 31999, below the system's own range. The
/// SSH tests take theirs for "nothing listens here" from it as well
/// ([`lease_for_good`]).
const COUNT: u16 = 4_000;

/// A port that is this test's own until this is dropped.
#[derive(Debug)]
pub struct Lease {
    port: u16,
    /// The lock; let go of when the file is closed.
    _held: File,
}

impl Lease {
    /// The port.
    pub fn port(&self) -> u16 {
        self.port
    }
}

/// A port nothing listens on and no other test holds.
///
/// # Panics
///
/// When the directory of the locks cannot be used, or every port is
/// taken.
pub fn lease() -> Lease {
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let directory = directory();
    // Two test programs side by side begin at different places.
    let start = u16::try_from(std::process::id() % u32::from(COUNT)).expect("below the count");
    for _ in 0..COUNT {
        let step = NEXT.fetch_add(1, Ordering::Relaxed) % COUNT;
        let port = FIRST + (start + step) % COUNT;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(directory.join(format!("{port}.lock")))
            .expect("the lock file of a port opens");
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => continue,
            Err(TryLockError::Error(error)) => panic!("the lock of port {port}: {error}"),
        }
        // Held by no test; and by nothing else right now.
        if !is_listened_on(port) {
            return Lease { port, _held: file };
        }
    }
    panic!("no free port between {FIRST} and {}", FIRST + COUNT - 1);
}

/// A port nothing listens on, for a test that is about just that. No other
/// test of any checkout gets it for as long as this process runs.
///
/// # Panics
///
/// As [`lease`].
pub fn lease_for_good() -> u16 {
    let lease = lease();
    let port = lease.port();
    std::mem::forget(lease);
    port
}

/// Whether a socket of this machine listens on the port, by the lists of the
/// kernel. Not tried out with a listener of our own: a program another
/// thread starts right then carries that listener until it runs, and the
/// test this port is for finds somebody listening where nobody does.
fn is_listened_on(port: u16) -> bool {
    let listed = |list: &str| {
        let text = std::fs::read_to_string(list).unwrap_or_else(|error| panic!("{list}: {error}"));
        text.lines().skip(1).any(|line| {
            let mut fields = line.split_whitespace().skip(1);
            let at = fields.next().and_then(|local| local.rsplit(':').next());
            // 0A: the state of a listener.
            fields.nth(1) == Some("0A")
                && at.and_then(|hex| u16::from_str_radix(hex, 16).ok()) == Some(port)
        })
    };
    listed("/proc/net/tcp")
        || (std::path::Path::new("/proc/net/tcp6").exists() && listed("/proc/net/tcp6"))
}

/// Where the locks are: a directory of this user alone, the same for every
/// test program.
fn directory() -> PathBuf {
    let me = std::fs::metadata("/proc/self")
        .expect("/proc/self is there")
        .uid();
    // A fixed place, not `TMPDIR`: two runs with different temporary
    // directories must still ask the same files, or they do not keep each
    // other from a port (finding TH-13 of the review).
    let directory = PathBuf::from(format!("/tmp/mimir-test-ports-{me}"));
    let made = std::fs::DirBuilder::new().mode(0o700).create(&directory);
    if let Err(error) = made {
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::AlreadyExists,
            "{}: {error}",
            directory.display()
        );
    }
    // Somebody else's directory under this name would let them hold every
    // port: the tests would hang on it, so they say it instead.
    let owner = std::fs::symlink_metadata(&directory)
        .expect("the directory of the port locks")
        .uid();
    assert_eq!(owner, me, "{} belongs to another user", directory.display());
    directory
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails if a listener is overlooked, whatever address it is on, or if
    /// the look itself listens.
    #[test]
    fn a_port_somebody_listens_on_is_seen() {
        let port = lease_for_good();
        assert!(!is_listened_on(port));
        for address in ["127.0.0.1", "0.0.0.0"] {
            let listener = std::net::TcpListener::bind((address, port)).unwrap();
            assert!(is_listened_on(port), "{address}");
            drop(listener);
            let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while is_listened_on(port) {
                assert!(std::time::Instant::now() < until, "it stays listed");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }

    /// Two leases are two ports, a port that is held is given to nobody,
    /// and a lease that was dropped is free again.
    ///
    /// Fails if `lease` gives a port out without holding its lock (the
    /// `try_lock` taken out): the second handle on the file then gets the
    /// lock.
    #[test]
    fn a_port_is_held_until_its_lease_is_dropped() {
        let first = lease();
        let second = lease();
        assert_ne!(first.port(), second.port());
        assert!((FIRST..FIRST + COUNT).contains(&first.port()));

        let file = directory().join(format!("{}.lock", first.port()));
        let other = OpenOptions::new().write(true).open(&file).unwrap();
        assert!(matches!(other.try_lock(), Err(TryLockError::WouldBlock)));
        drop(first);
        // Not at once: a program another thread starts right now carries the
        // file, and with it the lock, until it runs.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while other.try_lock().is_err() {
            assert!(std::time::Instant::now() < until, "the port stays held");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}
