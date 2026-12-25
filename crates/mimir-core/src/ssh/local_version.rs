//! Which OpenSSH the `ssh` of this machine is, and what an old one cannot
//! do (finding P10 of the portability audit; `docs/SPEC.md`, "Mindestens
//! OpenSSH 8.5").
//!
//! Mimir logs in with the system's `ssh` and leans on two things that are
//! younger than the `ssh` of some systems still in use:
//!
//! - `SSH_ASKPASS_REQUIRE` (OpenSSH 8.4): without it `ssh` never asks
//!   Mimir's helper for a stored password or passphrase; it asks in the
//!   pane, and nothing says why.
//! - `KnownHostsCommand` (OpenSSH 8.5): without it `ssh` does not hand over
//!   the key a host sent, so the page about a changed host key has no
//!   fingerprint that `ssh` itself vouches for.
//!
//! Both fall back to something safe by themselves: nothing is handed over
//! that the old `ssh` could mishandle. What was missing is the word about
//! it. The version is read once at start ([`SshClient::local_version`]),
//! and the program says what an old one means.
//!
//! `ssh -V` reads no configuration and connects to nothing.

use std::io::Read;
use std::process::Stdio;
use std::time::{Duration, Instant};

use super::SshClient;
use crate::spawn;

/// How long `ssh -V` may take. It prints one line and ends; an `ssh` that
/// does not is not waited for, and the start of the program does not hang
/// on it.
const PATIENCE: Duration = Duration::from_secs(2);
/// The most that is read of what it says. The line is short.
const MOST: u64 = 4096;

/// A version of OpenSSH, as far as it matters here: `9.2` of
/// `OpenSSH_9.2p1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct OpenSshVersion {
    pub major: u32,
    pub minor: u32,
}

impl OpenSshVersion {
    /// From here on `ssh` asks Mimir's helper for a stored password
    /// (`SSH_ASKPASS_REQUIRE`).
    pub const ASKS_THE_HELPER: Self = Self { major: 8, minor: 4 };
    /// From here on `ssh` hands over the key a host sent
    /// (`KnownHostsCommand`). The least version for everything Mimir does,
    /// as `docs/INSTALL.md` names it.
    pub const HANDS_OVER_HOST_KEYS: Self = Self { major: 8, minor: 5 };

    /// What this version cannot do of what Mimir asks of `ssh`.
    pub fn lacks(self) -> Lacks {
        if self < Self::ASKS_THE_HELPER {
            Lacks::HelperAndHostKeys
        } else if self < Self::HANDS_OVER_HOST_KEYS {
            Lacks::HostKeys
        } else {
            Lacks::Nothing
        }
    }
}

/// What an `ssh` is too old for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lacks {
    Nothing,
    /// The key a host sent is not handed over (before 8.5).
    HostKeys,
    /// Nor is a stored password or passphrase ever asked of Mimir (before
    /// 8.4).
    HelperAndHostKeys,
}

/// What the `ssh` of this machine says it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalSsh {
    OpenSsh(OpenSshVersion),
    /// It did not say, said something else than OpenSSH does, or is not
    /// there. Nothing is concluded from that: a login says what is wrong
    /// with an `ssh` that is missing.
    Unknown,
}

/// The version in what `ssh -V` says, for example
/// `OpenSSH_9.2p1 Debian-2+deb12u3, OpenSSL 3.0.15 3 Sep 2024`. `None` for
/// anything that does not name OpenSSH with a major and a minor number.
pub fn version_in(said: &str) -> Option<OpenSshVersion> {
    let after = said.split("OpenSSH_").nth(1)?;
    let (major, rest) = number_at_start(after)?;
    let (minor, _) = number_at_start(rest.strip_prefix('.')?)?;
    Some(OpenSshVersion { major, minor })
}

/// The number a text starts with, and what follows it. At most four
/// digits: a version, not whatever else starts with digits.
fn number_at_start(text: &str) -> Option<(u32, &str)> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 4 {
        return None;
    }
    let (number, rest) = text.split_at(digits);
    Some((number.parse().ok()?, rest))
}

impl SshClient {
    /// Asks the `ssh` of this client which version it is. Blocking, for the
    /// start of the program: it waits at most [`PATIENCE`].
    pub fn local_version(&self) -> LocalSsh {
        let mut ssh = self.blocking_process();
        // It says it on its error output.
        ssh.arg("-V")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let Ok(mut child) = spawn::start_blocking(&mut ssh) else {
            return LocalSsh::Unknown;
        };
        let until = Instant::now() + PATIENCE;
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return LocalSsh::Unknown;
                }
            }
        }
        // It has ended: what it said is in the pipe, and it is one line.
        let mut said = Vec::new();
        let Some(output) = child.stderr.take() else {
            return LocalSsh::Unknown;
        };
        if output.take(MOST).read_to_end(&mut said).is_err() {
            return LocalSsh::Unknown;
        }
        match version_in(&String::from_utf8_lossy(&said)) {
            Some(version) => LocalSsh::OpenSsh(version),
            None => LocalSsh::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(major: u32, minor: u32) -> OpenSshVersion {
        OpenSshVersion { major, minor }
    }

    // Fails when `version_in` reads another number than the one behind
    // `OpenSSH_` (for example the version of OpenSSL in the same line), or
    // takes a text without one for a version.
    #[test]
    fn the_version_is_the_one_behind_the_name_of_openssh() {
        for (said, wanted) in [
            (
                "OpenSSH_9.2p1 Debian-2+deb12u3, OpenSSL 3.0.15 3 Sep 2024",
                version(9, 2),
            ),
            (
                "OpenSSH_8.0p1, OpenSSL 1.1.1k  FIPS 25 Mar 2021",
                version(8, 0),
            ),
            (
                "OpenSSH_8.2p1 Ubuntu-4ubuntu0.11, OpenSSL 1.1.1f  31 Mar 2020",
                version(8, 2),
            ),
            (
                "OpenSSH_10.0p2 Debian-7, OpenSSL 3.5.1 1 Jul 2025",
                version(10, 0),
            ),
            ("OpenSSH_8.5", version(8, 5)),
            ("\nOpenSSH_8.4p1\n", version(8, 4)),
        ] {
            assert_eq!(version_in(said), Some(wanted), "{said}");
        }
        for said in [
            "",
            "Dropbear v2022.83",
            "OpenSSL 3.0.15 3 Sep 2024",
            "OpenSSH_",
            "OpenSSH_9",
            "OpenSSH_9.",
            "OpenSSH_.2",
            "OpenSSH_x.2",
            "OpenSSH_99999.1",
            "openssh_9.2",
        ] {
            assert_eq!(version_in(said), None, "{said:?}");
        }
    }

    // Fails when a boundary of `lacks` moves: 8.4 is the first that asks
    // the helper, 8.5 the first that hands over host keys, and a major
    // number counts before a minor one (10.0 is newer than 8.5).
    #[test]
    fn an_old_ssh_lacks_what_came_after_it() {
        assert_eq!(version(7, 9).lacks(), Lacks::HelperAndHostKeys);
        assert_eq!(version(8, 0).lacks(), Lacks::HelperAndHostKeys);
        assert_eq!(version(8, 3).lacks(), Lacks::HelperAndHostKeys);
        assert_eq!(version(8, 4).lacks(), Lacks::HostKeys);
        assert_eq!(version(8, 5).lacks(), Lacks::Nothing);
        assert_eq!(version(8, 9).lacks(), Lacks::Nothing);
        assert_eq!(version(9, 2).lacks(), Lacks::Nothing);
        assert_eq!(version(10, 0).lacks(), Lacks::Nothing);
    }

    // Fails when `local_version` concludes something from a program that
    // is not there or says nothing of a version: only what OpenSSH says of
    // itself is a version. Starts no `ssh`: the programs are `/bin/true`
    // and a path that does not exist.
    #[test]
    fn a_program_that_is_not_openssh_has_no_version() {
        for program in ["/nonexistent/mimir-test/ssh", "/bin/true"] {
            let mut client = SshClient::for_user(std::path::PathBuf::from("/nonexistent"));
            client.program = std::path::PathBuf::from(program);
            assert_eq!(client.local_version(), LocalSsh::Unknown, "{program}");
        }
    }
}
