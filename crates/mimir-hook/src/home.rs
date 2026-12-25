//! The home of the user this program runs as, as a fact (finding J4 of the
//! review of 24 December 2026; `docs/SPEC.md`, "Wo ein Befehl steht").
//!
//! The judge knew a home by how its path is spelled (`~`, `$HOME`,
//! `/home/<name>`, `/root`). On a machine where homes lie elsewhere
//! (`/var/home/dev`, `/srv/agent`) a working directory inside one said
//! nothing. The account database says where the home is, whatever it is
//! called, and no variable an agent can set changes that: `HOME` is not
//! read, and the shell around this program hands it none.
//!
//! Read from `/etc/passwd`, where the accounts of nearly every machine
//! stand; an account that is not there (LDAP, systemd-homed) is asked of
//! `getent` at its fixed place, which reads whatever source the system is
//! set up with. Without either the judge knows homes by their spelling, as
//! before.
//!
//! **The whole lookup has a deadline** (finding K5 of the review of the
//! second pass, 24 December 2026). A source of accounts that stalls (LDAP,
//! sssd) or a home on a mount that hangs kept the hook in `getent` or in
//! `canonicalize` until its three seconds were over: every call was a
//! question, also one the first look denies, and one `getent` was left
//! behind per call. Now the lookup runs beside the caller, who waits for
//! it no longer than it is told; `getent` is ended a little before that
//! ([`GETENT_AHEAD`]), so that it is collected while the caller still waits; and
//! what is not known by then is not known: the judge reads homes by their
//! spelling, which is what it did before there was a lookup.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// More than a file of accounts ever has.
const MOST_ACCOUNT_BYTES: u64 = 4 << 20;
/// Where `getent` is, never looked up on a `PATH`.
const GETENT: [&str; 2] = ["/usr/bin/getent", "/bin/getent"];
/// More than one line of an account ever has.
const MOST_LINE_BYTES: u64 = 64 << 10;
/// How long between two looks at whether `getent` has ended.
const PAUSE: Duration = Duration::from_millis(5);
/// How much earlier than the caller's deadline `getent` has to have ended
/// (finding L16 of the third review of the judge, 24 December 2026). The
/// lookup notices a deadline up to one [`PAUSE`] late; with one deadline for
/// both, a caller that went on at once (a fast judge, no socket) ended the
/// program in that time and left the `getent` that was to be collected.
const GETENT_AHEAD: Duration = Duration::from_millis(20);

/// By when `getent` has to have ended for a caller that waits until `until`.
fn getent_until(until: Instant) -> Instant {
    until.checked_sub(GETENT_AHEAD).unwrap_or(until)
}

/// The home in one line of the account database
/// (`name:password:uid:gid:comment:home:shell`), if the line is that of
/// this user and names an absolute path. A line that begins with `#` is a
/// comment, as the C library reads the file.
fn home_in_line(line: &str, uid: u32) -> Option<String> {
    if line.trim_start().starts_with('#') {
        return None;
    }
    let mut fields = line.split(':');
    // The name and the password.
    fields.next()?;
    fields.next()?;
    if fields.next()?.parse::<u32>().ok()? != uid {
        return None;
    }
    // The group and the comment, then the home.
    let home = fields.nth(2)?;
    home.starts_with('/').then(|| home.to_owned())
}

/// The home of this user in the file of accounts.
fn home_in_file(uid: u32) -> Option<String> {
    let mut text = String::new();
    std::fs::File::open("/etc/passwd")
        .ok()?
        .take(MOST_ACCOUNT_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    text.lines().find_map(|line| home_in_line(line, uid))
}

/// The home of this user as `getent` says it, if it says it before
/// `until`. A `getent` that has not ended by then is ended, and waited
/// for, so that none is left behind.
fn home_by_getent(uid: u32, until: Instant) -> Option<String> {
    GETENT.iter().find_map(|program| {
        let mut asked = Command::new(program)
            .arg("passwd")
            .arg(uid.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let status = loop {
            match asked.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if Instant::now() < until => std::thread::sleep(PAUSE),
                _ => break None,
            }
        };
        if !status.is_some_and(|status| status.success()) {
            let _ = asked.kill();
            let _ = asked.wait();
            return None;
        }
        // It has ended: what it wrote, one line, is in the pipe.
        let mut text = String::new();
        asked
            .stdout
            .take()?
            .take(MOST_LINE_BYTES)
            .read_to_string(&mut text)
            .ok()?;
        text.lines().find_map(|line| home_in_line(line, uid))
    })
}

/// The homes of this user: the directory the account database names, and
/// what it resolves to where that is another path (a home behind a link).
/// Empty where the database names none, and where it does not say so
/// within `patience`; only the first where resolving it takes longer.
/// `slower` makes the lookup take that much longer (a test's stand-in for
/// a source of accounts that stalls).
pub(crate) fn homes(patience: Duration, slower: Option<Duration>) -> Vec<String> {
    let until = Instant::now() + patience;
    let (found, homes) = mpsc::channel::<String>();
    let looking = std::thread::Builder::new().spawn(move || {
        if let Some(slower) = slower {
            std::thread::sleep(slower);
        }
        let uid = rustix::process::getuid().as_raw();
        let Some(home) = home_in_file(uid).or_else(|| home_by_getent(uid, getent_until(until)))
        else {
            return;
        };
        // First the home itself: resolving it may wait for a mount.
        if found.send(home.clone()).is_err() {
            return;
        }
        let resolved = std::fs::canonicalize(&home)
            .ok()
            .and_then(|path| path.to_str().map(str::to_owned))
            .filter(|resolved| *resolved != home);
        if let Some(resolved) = resolved {
            let _ = found.send(resolved);
        }
    });
    let mut known = Vec::new();
    if looking.is_err() {
        return known;
    }
    // Until the lookup has ended (its end closes the channel) or the
    // deadline has come. A lookup that is still going on then is left to
    // itself; it ends with the program.
    while let Ok(home) = homes.recv_timeout(until.saturating_duration_since(Instant::now())) {
        known.push(home);
    }
    known
}

#[cfg(test)]
mod tests {
    use super::{getent_until, home_in_line, GETENT_AHEAD, PAUSE};
    use std::time::{Duration, Instant};

    /// Finding L16. The production change this fails for: `getent_until`
    /// giving the caller's own deadline again, or a head start no longer
    /// than the lookup's own pause. It does not see whether `homes` asks
    /// `getent_until`; no test starts a `getent` that hangs.
    #[test]
    fn getent_has_to_end_before_the_caller_stops_waiting() {
        let until = Instant::now() + Duration::from_secs(1);
        assert_eq!(until - getent_until(until), GETENT_AHEAD);
        assert!(GETENT_AHEAD >= PAUSE * 2);
    }

    /// The production change this fails for: taking the home from another
    /// field of the line, from the line of another user, or a home that is
    /// no absolute path.
    #[test]
    fn the_home_is_the_sixth_field_of_the_line_of_this_user() {
        let line = "dev:x:1000:1000:Dev,,,:/var/home/dev:/bin/bash";
        assert_eq!(home_in_line(line, 1000).as_deref(), Some("/var/home/dev"));
        assert_eq!(home_in_line(line, 1001), None);
        assert_eq!(
            home_in_line("agent:x:998:998::/srv/agent:/usr/sbin/nologin", 998).as_deref(),
            Some("/srv/agent")
        );
        for line in [
            "",
            "dev:x:1000",
            "dev:x:1000:1000:Dev",
            "dev:x:1000:1000:Dev:relative:/bin/sh",
            "dev:x:abc:1000:Dev:/home/dev:/bin/sh",
            "# dev:x:1000:1000:Dev:/home/dev:/bin/sh",
        ] {
            assert_eq!(home_in_line(line, 1000), None, "{line}");
        }
    }
}
