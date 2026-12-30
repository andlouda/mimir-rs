//! Hands an address on the web to the program the user has for it
//! (finding P10 of the fifth review; `docs/SPEC.md`, "Wie Mimir Programme
//! startet"). Mimir connects to nothing itself.
//!
//! GPUI has a function for this, and Mimir never calls it: on Linux GPUI
//! 0.3.0 starts `xdg-open` first and asks the portal over D-Bus only where
//! every launcher failed (`gpui_platform_linux`, `run_open_commands`). That
//! start does not take the turn of [`crate::spawn`], so the browser could
//! take Mimir's end of a pane along. A test in `spawn.rs` reads the sources
//! of the window and fails on a use of it.
//!
//! - Only an address that passes [`is_web_link`] is handed on. It starts
//!   with `http`, so it is never an option of the launcher, and it is one
//!   argument: no shell reads it.
//! - The launcher gets no terminal and nothing of Mimir's to read or write,
//!   and a process group of its own: Ctrl+C where Mimir was started does
//!   not end the browser.
//! - A thread waits for its end, so that nothing of it is left behind.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use mimir_term::links::is_web_link;

use crate::spawn;

/// The programs that open an address, the first one that can. `xdg-open`
/// follows what the user set for the desktop; `gio` is there where a
/// desktop has no `xdg-utils`.
const LAUNCHERS: [&[&str]; 2] = [&["xdg-open"], &["gio", "open"]];

/// Why an address was not handed on.
#[derive(Debug, thiserror::Error)]
pub enum OpenLinkError {
    /// It is not one that may be opened. The address is not repeated.
    #[error("this is not an address that may be opened")]
    NotALink,
    #[error("cannot start a thread for it: {0}")]
    Thread(io::Error),
}

/// Opens an address on the web with the program the user has for it.
///
/// `environment` says where the environment of the programs Mimir starts
/// differs from its own, as for the programs in the panes
/// ([`crate::CoreOptions::environment`]). Returns at once: a launcher
/// may run for as long as the browser does.
pub fn open_link(url: &str, environment: &[(String, Option<String>)]) -> Result<(), OpenLinkError> {
    let launchers = LAUNCHERS
        .iter()
        .filter_map(|words| {
            let (program, arguments) = words.split_first()?;
            // Outside every pane: by its whole path (`crate::helpers`).
            let program = crate::helpers::path_of(program).to_str()?.to_owned();
            let arguments = arguments.iter().map(|word| (*word).to_owned());
            Some(std::iter::once(program).chain(arguments).collect())
        })
        .collect();
    open_with(launchers, url, environment).map(drop)
}

/// The same in a run that a test drives (`docs/SPEC.md`, "Testmodus"): with
/// this program and no other, so that no test opens the user's browser.
#[cfg(feature = "test-mode")]
pub fn open_link_with(
    program: &std::path::Path,
    url: &str,
    environment: &[(String, Option<String>)],
) -> Result<(), OpenLinkError> {
    let launcher = vec![program.to_string_lossy().into_owned()];
    open_with(vec![launcher], url, environment).map(drop)
}

/// [`open_link`] with these launchers. The thread ends with the launcher
/// and says whether one succeeded.
fn open_with(
    launchers: Vec<Vec<String>>,
    url: &str,
    environment: &[(String, Option<String>)],
) -> Result<std::thread::JoinHandle<bool>, OpenLinkError> {
    if !is_web_link(url) {
        return Err(OpenLinkError::NotALink);
    }
    let url = url.to_owned();
    let environment = environment.to_vec();
    std::thread::Builder::new()
        .name("open-link".to_owned())
        .spawn(move || {
            launchers.iter().any(|launcher| {
                let Some((program, arguments)) = launcher.split_first() else {
                    return false;
                };
                let mut command = Command::new(program);
                command
                    .args(arguments)
                    .arg(&url)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .process_group(0);
                for (name, value) in &environment {
                    match value {
                        Some(value) => command.env(name, value),
                        None => command.env_remove(name),
                    };
                }
                // Waiting for it here is what reaps it.
                spawn::start_blocking(&mut command)
                    .and_then(|mut child| child.wait())
                    .is_ok_and(|status| status.success())
            })
        })
        .map_err(OpenLinkError::Thread)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// A launcher that writes down how it was started, and ends with this
    /// code. A script run by the shell and not a program written here: the
    /// other tests start programs at the same time, and one that is still
    /// open for writing in one of them cannot be started.
    fn launcher(directory: &Path, name: &str, code: u8) -> Vec<String> {
        let script = directory.join(name);
        let said = directory.join(format!("{name}.said"));
        std::fs::write(
            &script,
            format!(
                "{{ echo \"$#\"; for word in \"$@\"; do echo \"$word\"; done\n\
                 echo \"${{MIMIR_TEST_GIVEN-unset}} ${{HOME-unset}}\"\n\
                 for end in 0 1 2; do readlink \"/proc/$$/fd/$end\"; done; }} \
                 >'{}'\nexit {code}\n",
                said.display()
            ),
        )
        .unwrap();
        vec![
            "/bin/sh".to_owned(),
            script.to_str().unwrap().to_owned(),
            "open".to_owned(),
        ]
    }

    fn said(directory: &Path, name: &str) -> Option<Vec<String>> {
        let text = std::fs::read_to_string(directory.join(format!("{name}.said"))).ok()?;
        Some(text.lines().map(str::to_owned).collect())
    }

    /// Fails if a shell reads the address, if the launcher gets another
    /// environment than the programs in the panes, or anything but
    /// `/dev/null` to read.
    #[test]
    fn a_launcher_gets_the_address_as_one_word_and_nothing_to_read() {
        let directory = tempfile::tempdir().unwrap();
        let url = "https://example.org/a?b=$(touch${IFS}x)&c='d';e#f";
        let opened = open_with(
            vec![launcher(directory.path(), "first", 0)],
            url,
            &[
                ("MIMIR_TEST_GIVEN".to_owned(), Some("given".to_owned())),
                ("HOME".to_owned(), None),
            ],
        )
        .unwrap();
        assert!(opened.join().unwrap());
        let said = said(directory.path(), "first").expect("the launcher ran");
        assert_eq!(said[..4], ["2", "open", url, "given unset"]);
        assert_eq!(said[4], "/dev/null", "nothing to read");
        assert_eq!(said[6], "/dev/null", "no terminal for its errors");
    }

    #[test]
    fn the_next_launcher_is_tried_only_where_one_could_not() {
        let directory = tempfile::tempdir().unwrap();
        let url = "https://example.org/";
        let launchers = vec![
            vec!["/nonexistent/mimir-test-launcher".to_owned()],
            launcher(directory.path(), "fails", 3),
            launcher(directory.path(), "opens", 0),
            launcher(directory.path(), "never", 0),
        ];
        assert!(open_with(launchers, url, &[]).unwrap().join().unwrap());
        assert!(said(directory.path(), "fails").is_some());
        assert!(said(directory.path(), "opens").is_some());
        assert_eq!(said(directory.path(), "never"), None);
    }

    /// Whoever calls it, the rule for links holds: nothing starts for
    /// anything else.
    #[test]
    fn nothing_but_an_address_on_the_web_starts_a_program() {
        let directory = tempfile::tempdir().unwrap();
        for refused in [
            "",
            "--help",
            "file:///etc/passwd",
            "/etc/passwd",
            "javascript:alert(1)",
            "https://user@example.org/",
            "https://example.org/a b",
        ] {
            let opened = open_with(vec![launcher(directory.path(), "any", 0)], refused, &[]);
            assert!(
                matches!(opened, Err(OpenLinkError::NotALink)),
                "{refused:?}"
            );
            assert!(matches!(
                open_link(refused, &[]),
                Err(OpenLinkError::NotALink)
            ));
        }
        assert_eq!(said(directory.path(), "any"), None);
    }
}
