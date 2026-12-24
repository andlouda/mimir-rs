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

use std::io::Read;
use std::process::{Command, Stdio};

/// More than a file of accounts ever has.
const MOST_ACCOUNT_BYTES: u64 = 4 << 20;
/// Where `getent` is, never looked up on a `PATH`.
const GETENT: [&str; 2] = ["/usr/bin/getent", "/bin/getent"];

/// The home in one line of the account database
/// (`name:password:uid:gid:comment:home:shell`), if the line is that of
/// this user and names an absolute path.
fn home_in_line(line: &str, uid: u32) -> Option<String> {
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

/// The home of this user as `getent` says it.
fn home_by_getent(uid: u32) -> Option<String> {
    GETENT.iter().find_map(|program| {
        let output = Command::new(program)
            .arg("passwd")
            .arg(uid.to_string())
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8(output.stdout).ok()?;
        text.lines().find_map(|line| home_in_line(line, uid))
    })
}

/// The homes of this user: the directory the account database names, and
/// what it resolves to where that is another path (a home behind a link).
/// Empty where the database names none.
pub(crate) fn homes() -> Vec<String> {
    let uid = rustix::process::getuid().as_raw();
    let Some(home) = home_in_file(uid).or_else(|| home_by_getent(uid)) else {
        return Vec::new();
    };
    let resolved = std::fs::canonicalize(&home)
        .ok()
        .and_then(|path| path.to_str().map(str::to_owned))
        .filter(|resolved| *resolved != home);
    std::iter::once(home).chain(resolved).collect()
}

#[cfg(test)]
mod tests {
    use super::home_in_line;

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
