//! The local file with the user's own shell settings, which Mimir carries
//! into the shell of a new pane on a host (`docs/SPEC.md`,
//! "Shell-Einstellungen ohne Dateien"; finding R37 of the seventh review).
//!
//! What stands in that file runs on every host whose profile names it, with
//! the user's rights there. A program on this machine that may write the
//! file, an agent for one, reached all of them that way: the seal of the
//! profile held the path and not what is in the file.
//!
//! So the vault keeps a digest of the file under a seal of its own, one for
//! each profile ([`KIND`]):
//!
//! - It is sealed as the user names the file in the profile ([`after_save`])
//!   and as they say yes in the pane ([`Seen::seal`]). A save of anything
//!   else in the profile seals nothing: a change by somebody else would go
//!   with it.
//! - A pane whose file is not as sealed asks before anything is sent, on the
//!   way of the question about the way of a profile.
//! - What is sent is what was looked at: the shell gets the file only with
//!   the digest the pane was opened with ([`read`]).
//!
//! While the vault is locked nothing of this is needed: the profile counts as
//! unsealed then, and no file goes along (`crate::profiles::restricted`).
//! Without a vault nothing is sealed and nothing asked, as everywhere.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use mimir_proto::ssh::{ShellSettingsProblem, SshProfile, SshShell};
use mimir_proto::ProfileRestriction;

use crate::seal::{Reading, Seals};
use crate::ssh::MAX_SHELL_SETTINGS;

/// The kind of the seal over such a file, by the id of the profile.
pub const KIND: &str = "shell_settings_file";

/// Why the file was not sent: for the window, and in words for the pane.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{detail}")]
pub struct Refused {
    pub problem: ShellSettingsProblem,
    pub detail: String,
}

impl Refused {
    pub(crate) fn new(problem: ShellSettingsProblem, detail: impl Into<String>) -> Self {
        Self {
            problem,
            detail: detail.into(),
        }
    }
}

/// The file a profile names, if its shell starts with one. A path that
/// starts with `~/` is below the home.
pub(crate) fn file_of(profile: &SshProfile, home: Option<&Path>) -> Option<PathBuf> {
    if profile.shell != SshShell::Own {
        return None;
    }
    Some(match profile.shell_settings.strip_prefix("~/") {
        Some(below) => home.unwrap_or(Path::new("")).join(below),
        None => PathBuf::from(&profile.shell_settings),
    })
}

fn digest_of(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The text of the file. Blocking.
fn text_of(file: &Path) -> Result<String, Refused> {
    let unreadable = |failure: std::io::Error| {
        Refused::new(
            ShellSettingsProblem::Unreadable,
            format!("the file with the shell settings cannot be read: {failure}"),
        )
    };
    let too_large = || {
        Refused::new(
            ShellSettingsProblem::TooLarge,
            format!("the file with the shell settings is larger than {MAX_SHELL_SETTINGS} bytes"),
        )
    };
    // Looked at before it is opened: a pipe in its place would keep the
    // reader waiting.
    let found = std::fs::metadata(file).map_err(unreadable)?;
    if !found.is_file() {
        return Err(Refused::new(
            ShellSettingsProblem::Unreadable,
            "the file with the shell settings cannot be read: it is no regular file",
        ));
    }
    let mut bytes = Vec::new();
    File::open(file)
        .map_err(unreadable)?
        .take(MAX_SHELL_SETTINGS as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    if bytes.len() > MAX_SHELL_SETTINGS {
        return Err(too_large());
    }
    let text = String::from_utf8(bytes).map_err(|_| {
        Refused::new(
            ShellSettingsProblem::NotText,
            "the file with the shell settings is not text",
        )
    })?;
    if text.contains('\0') {
        return Err(Refused::new(
            ShellSettingsProblem::NotText,
            "the file with the shell settings has a NUL character",
        ));
    }
    Ok(text)
}

/// The file as a pane was opened with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) file: PathBuf,
    /// `None` where it did not read: then nothing is sent, also if it reads
    /// a moment later.
    digest: Option<String>,
}

impl Seen {
    /// Looks at the file. Blocking.
    pub(crate) fn of(file: PathBuf) -> Self {
        let digest = text_of(&file).ok().as_deref().map(digest_of);
        Self { file, digest }
    }

    /// The path, as the question shows it.
    pub(crate) fn path(&self) -> String {
        self.file.to_string_lossy().into_owned()
    }

    fn content(&self) -> Option<serde_json::Value> {
        let digest = self.digest.as_ref()?;
        Some(serde_json::json!({ "path": self.path(), "digest": digest }))
    }

    /// Why the pane of this profile has to ask before the file is sent;
    /// `None` where it is as sealed, where nothing is sealed, and where it
    /// does not read (the pane says that when its shell is to start).
    pub(crate) fn asks(&self, seals: &Seals, profile: &str) -> Option<ProfileRestriction> {
        let content = self.content()?;
        match seals.reading() {
            Reading::Unsealed | Reading::Held(_) => None,
            // The profile counted a moment ago and the vault was locked
            // since: what cannot be checked is asked about.
            Reading::Withheld(_) => Some(ProfileRestriction::ShellSettingsNotSealed),
            Reading::Open(opened) => match opened.kept_of(KIND, profile) {
                Some(sealed) if sealed == content => None,
                Some(_) => Some(ProfileRestriction::ShellSettingsChanged),
                None => Some(ProfileRestriction::ShellSettingsNotSealed),
            },
        }
    }

    /// The user saw the path in the question and said yes to the file as it
    /// was looked at. Where the vault does not take it, the yes holds for
    /// this run alone.
    pub(crate) fn seal(&self, seals: &Seals, profile: &str) -> bool {
        self.content()
            .is_some_and(|content| seals.seal_written(KIND, profile, &content))
    }
}

/// The user saved this profile in the window. If they named another file
/// than `before`, the file as it is now is what they mean. `now` is the
/// profile as a use reads it: without its seal it has no file.
pub(crate) fn after_save(
    seals: &Seals,
    home: Option<&Path>,
    before: Option<&SshProfile>,
    now: &SshProfile,
) {
    let file = file_of(now, home);
    if before.and_then(|before| file_of(before, home)) == file {
        return;
    }
    match file {
        Some(file) => {
            let seen = Seen::of(file);
            // One that does not read is asked about once it does.
            if !seen.seal(seals, &now.id) {
                seals.unseal(KIND, &now.id);
            }
        }
        None => {
            seals.unseal(KIND, &now.id);
        }
    }
}

/// The text to send, if the file still is what the pane was opened with.
pub(crate) async fn read(seen: Seen) -> Result<String, Refused> {
    let read = tokio::task::spawn_blocking(move || {
        let text = text_of(&seen.file)?;
        if seen.digest.as_deref() != Some(digest_of(&text).as_str()) {
            return Err(Refused::new(
                ShellSettingsProblem::Changed,
                "the file with the shell settings changed while the pane was opened",
            ));
        }
        Ok(text)
    });
    read.await.unwrap_or_else(|_| {
        Err(Refused::new(
            ShellSettingsProblem::Unreadable,
            "the file with the shell settings cannot be read",
        ))
    })
}

#[cfg(test)]
#[path = "own_shell_tests.rs"]
mod tests;
