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

use std::io::Read;
use std::path::{Path, PathBuf};

use mimir_proto::ssh::{ShellDiff, ShellSettingsProblem, SshProfile, SshShell};
use mimir_proto::ProfileRestriction;

use crate::seal::{Reading, Seals};
use crate::secrets::{Secret, SecretId, SecretSource};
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
    // Opened without waiting, and what was opened is asked what it is: a
    // pipe put there after a look at the name would keep the reader waiting
    // for good (`crate::plain_file`).
    let mut bytes = Vec::new();
    crate::plain_file::open(file, true)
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
    /// What changed since the user last said yes to the file, where that
    /// was looked up ([`Seen::compare`]) and the text of then is kept.
    difference: Option<ShellDiff>,
}

/// The name under which the vault keeps the text of the file of a profile
/// as the user last said yes to it. `None` if this cannot be the id of a
/// profile.
fn kept_name(profile: &str) -> Option<SecretId> {
    SecretId::new(&format!("{KEPT_UNDER}{profile}"))
}

const KEPT_UNDER: &str = "shell-settings/";

/// The profile whose text the vault keeps under this name, for its page;
/// `None` for every other name.
pub(crate) fn profile_of_kept(id: &SecretId) -> Option<String> {
    let profile = id.as_str().strip_prefix(KEPT_UNDER)?;
    crate::audit::is_profile_id(profile).then(|| profile.to_owned())
}

/// Forgets the kept text of a profile: its file is another one now, or the
/// profile is gone. What cannot be deleted proves nothing later: a kept
/// text counts only with the seal of its digest.
pub(crate) fn forget_text(kept: &dyn SecretSource, profile: &str) {
    if let Some(name) = kept_name(profile) {
        let _ = kept.delete(&name);
    }
}

impl Seen {
    /// Looks at the file. Blocking.
    pub(crate) fn of(file: PathBuf) -> Self {
        let digest = text_of(&file).ok().as_deref().map(digest_of);
        Self {
            file,
            digest,
            difference: None,
        }
    }

    /// What changed since the last yes, for the question ([`Seen::compare`]
    /// looked it up).
    pub(crate) fn difference(&self) -> Option<&ShellDiff> {
        self.difference.as_ref()
    }

    /// Looks up what changed in the file since the user last said yes to
    /// it, for a question about a changed file (decision of the owner of 24
    /// December 2026). The text of then is the one the vault keeps
    /// ([`Seen::keep_text`]), and it counts only if it is the text whose
    /// digest stands under the seal: a text somebody else put there, or an
    /// older one, shows nothing. Nothing either where the file does not
    /// read as it was looked at. Blocking.
    pub(crate) fn compare(&mut self, seals: &Seals, kept: &dyn SecretSource, profile: &str) {
        self.difference = (|| {
            let Reading::Open(opened) = seals.reading() else {
                return None;
            };
            let sealed = opened.kept_of(KIND, profile)?;
            let sealed = sealed.get("digest")?.as_str()?.to_owned();
            let then = kept.get(&kept_name(profile)?).ok()??;
            let then = std::str::from_utf8(then.expose()).ok()?.to_owned();
            if digest_of(&then) != sealed {
                return None;
            }
            let now = text_of(&self.file).ok()?;
            if self.digest.as_deref() != Some(digest_of(&now).as_str()) {
                return None;
            }
            Some(ShellDiff::between(&then, &now))
        })();
    }

    /// Keeps the text of the file as the user said yes to it, beside the
    /// seal of its digest, so that the next question about a changed file
    /// can show what changed. Only the text that was looked at: a file that
    /// changed since is not kept (and its digest is not the sealed one).
    /// Where the vault does not take it, the next question shows no
    /// difference and still asks. `true` if it is kept. Blocking.
    pub(crate) fn keep_text(&self, kept: &dyn SecretSource, profile: &str) -> bool {
        let (Some(name), Ok(text)) = (kept_name(profile), text_of(&self.file)) else {
            return false;
        };
        if self.digest.as_deref() != Some(digest_of(&text).as_str()) {
            return false;
        }
        kept.put(&name, &Secret::new(text.into_bytes())).is_ok()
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
#[cfg(test)]
pub(crate) fn after_save(
    seals: &Seals,
    home: Option<&Path>,
    before: Option<&SshProfile>,
    now: &SshProfile,
) {
    after_save_keeping(seals, None, home, before, now);
}

/// [`after_save`], with the place that keeps the text of the file the user
/// meant (the vault), if there is one: the text of the file as it is sealed
/// now is kept, and that of a file the profile no longer names is
/// forgotten.
pub(crate) fn after_save_keeping(
    seals: &Seals,
    kept: Option<&dyn SecretSource>,
    home: Option<&Path>,
    before: Option<&SshProfile>,
    now: &SshProfile,
) {
    let file = file_of(now, home);
    if before.and_then(|before| file_of(before, home)) == file {
        return;
    }
    let sealed = file.is_some_and(|file| {
        let seen = Seen::of(file);
        // One that does not read is asked about once it does.
        let sealed = seen.seal(seals, &now.id);
        if let (true, Some(kept)) = (sealed, kept) {
            seen.keep_text(kept, &now.id);
        }
        sealed
    });
    if !sealed {
        seals.unseal(KIND, &now.id);
        if let Some(kept) = kept {
            forget_text(kept, &now.id);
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
