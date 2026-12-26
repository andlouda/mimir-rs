//! Mimir's note beside the settings file of a host of which rules of
//! `permissions.deny` stood there when it added its own
//! (`settings.json.mimir-rules`; finding HT-M4 of the review of 25 December
//! 2026, [`crate::remote_hooks::RulesMark`]).
//!
//! One number in a file for the user alone, written after a setup that adds
//! Mimir's rules and taken away with them. It holds nothing of the file:
//! sixteen bits, one for each rule of Mimir's own list. Both scripts are one
//! word for every login shell and take every name as a word of their own.

use super::{Most, SshHost, SSH_FAILED};
use crate::host::HostError;
use crate::remote_hooks::{MarkWrite, RulesMark, CLAUDE_DIRECTORY, SETTINGS_FILE};

/// Says what the note beside the file `$1/$2` below the home holds: `mark
/// none`, `mark <number>`, or `mark bad` for a link, a file of another
/// user, anything that is no regular file and a file that holds no number.
/// Reads only.
pub(super) const READ_MARK: &str = r#"PATH=/usr/local/bin:/usr/bin:/bin:$PATH; export PATH; cd -- "$HOME" || exit 125; d=./$1; m=$d/$2.mimir-rules; if [ -L "$d" ] || [ -L "$m" ]; then echo "mark bad"; elif [ -f "$m" ]; then if [ -O "$m" ]; then n=$(head -c 6 -- "$m" 2>/dev/null | tr -d "\n"); if [ -n "$n" ] && [ -z "$(printf %s "$n" | tr -d 0123456789)" ]; then echo "mark $n"; else echo "mark bad"; fi; else echo "mark bad"; fi; elif [ -e "$m" ]; then echo "mark bad"; else echo "mark none"; fi"#;

/// Writes the number `$3` as the note beside the file `$1/$2` below the
/// home, for the user alone, beside it first and then renamed into place;
/// with `remove` in the place of the number the note goes. A link at its
/// place is taken away, never followed; `~/.claude` that is a link is left
/// alone (46), and where there is no `~/.claude` nothing is made.
pub(super) const WRITE_MARK: &str = r#"PATH=/usr/local/bin:/usr/bin:/bin:$PATH; export PATH; cd -- "$HOME" || exit 125; umask 077; d=./$1; m=$d/$2.mimir-rules; if [ -L "$d" ]; then exit 46; fi; [ -d "$d" ] || exit 0; if [ -L "$m" ]; then rm -f -- "$m" || exit 1; fi; if [ -e "$m" ]; then [ -f "$m" ] || exit 47; fi; case $3 in remove) rm -f -- "$m" || exit 1;; *) [ -n "$3" ] && [ -z "$(printf %s "$3" | tr -d 0123456789)" ] || exit 1; t=$(mktemp "$d/.$2.mimir-rules-XXXXXXXXXX") || exit 1; printf "%s\n" "$3" >| "$t" && mv -f -- "$t" "$m" || { rm -f -- "$t"; exit 1; };; esac; exit 0"#;

/// What [`READ_MARK`] printed. Anything that is not exactly one of its
/// three lines, and a number that is none of sixteen bits, is "not known":
/// then no rule is taken.
pub(crate) fn parse_mark(told: &[u8]) -> RulesMark {
    let Some(word) = std::str::from_utf8(told)
        .ok()
        .and_then(|text| text.strip_suffix('\n'))
        .and_then(|line| line.strip_prefix("mark "))
    else {
        return RulesMark::NotKnown;
    };
    if word == "none" {
        return RulesMark::None;
    }
    let plain = !word.is_empty()
        && word.len() <= 5
        && word.bytes().all(|byte| byte.is_ascii_digit())
        && (word == "0" || !word.starts_with('0'));
    match word.parse::<u16>() {
        Ok(bits) if plain => RulesMark::Listed(bits),
        _ => RulesMark::NotKnown,
    }
}

impl SshHost {
    /// See `Host::read_rules_mark`. A host that does not answer, or says
    /// something else, leaves it not known.
    pub(super) async fn read_mark(&self) -> RulesMark {
        let words = [CLAUDE_DIRECTORY, SETTINGS_FILE];
        match self
            .side_within(READ_MARK, &words, None, Most::Whole(64))
            .await
        {
            Ok(told) => parse_mark(&told),
            Err(_) => RulesMark::NotKnown,
        }
    }

    /// See `Host::write_rules_mark`.
    pub(super) async fn write_mark(&self, write: MarkWrite) -> Result<(), HostError> {
        let number;
        let word = match write {
            MarkWrite::Leave => return Ok(()),
            MarkWrite::Remove => "remove",
            MarkWrite::Set(bits) => {
                number = bits.to_string();
                number.as_str()
            }
        };
        let words = [CLAUDE_DIRECTORY, SETTINGS_FILE, word];
        match self.side_once(WRITE_MARK, &words, None).await {
            Ok(_) => Ok(()),
            Err(HostError::Failed(SSH_FAILED)) => Err(HostError::NotConnected),
            Err(failure) => Err(failure),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Stdio;

    use super::*;

    fn run(home: &Path, script: &str, words: &[&str]) -> (Option<i32>, Vec<u8>) {
        let told = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .arg("mimir")
            .args(words)
            .env("HOME", home)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .unwrap();
        (told.status.code(), told.stdout)
    }

    fn read(home: &Path) -> RulesMark {
        let (code, told) = run(home, READ_MARK, &[".claude", "settings.json"]);
        assert_eq!(code, Some(0));
        parse_mark(&told)
    }

    fn write(home: &Path, word: &str) -> Option<i32> {
        run(home, WRITE_MARK, &[".claude", "settings.json", word]).0
    }

    /// Finding HT-M4. Guards both scripts as the host runs them and the
    /// strict reading: a note is read back as it was written, goes with
    /// `remove`, and whatever is not exactly a note is "not known" (never
    /// "none", which would hand the question back to the backup).
    #[test]
    fn the_note_is_read_back_as_written_and_anything_else_is_not_known() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let claude = home.join(".claude");
        let note = claude.join("settings.json.mimir-rules");
        // No `~/.claude`: nothing is there and nothing is made.
        assert_eq!(read(home), RulesMark::None);
        assert_eq!(write(home, "5"), Some(0));
        assert!(!claude.exists());
        std::fs::create_dir(&claude).unwrap();
        for bits in [0_u16, 5, u16::MAX] {
            assert_eq!(write(home, &bits.to_string()), Some(0));
            assert_eq!(read(home), RulesMark::Listed(bits));
        }
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&note).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // Nothing is left beside it.
        assert_eq!(std::fs::read_dir(&claude).unwrap().count(), 1);
        // Not a number: not written, and the old note stands.
        for word in ["", "1 2", "x", "-1", "$(touch pwned)"] {
            assert_eq!(write(home, word), Some(1), "{word}");
        }
        assert_eq!(read(home), RulesMark::Listed(u16::MAX));
        assert!(!home.join("pwned").exists() && !claude.join("pwned").exists());
        // What is no note of Mimir's is not known.
        for content in ["", "70000\n", "1x\n", "007\n", "abc"] {
            std::fs::write(&note, content).unwrap();
            assert_eq!(read(home), RulesMark::NotKnown, "{content:?}");
        }
        std::fs::remove_file(&note).unwrap();
        let elsewhere = home.join("elsewhere");
        std::fs::write(&elsewhere, "3\n").unwrap();
        std::os::unix::fs::symlink(&elsewhere, &note).unwrap();
        assert_eq!(read(home), RulesMark::NotKnown);
        // A link is taken away, not written through.
        assert_eq!(write(home, "9"), Some(0));
        assert_eq!(std::fs::read(&elsewhere).unwrap(), b"3\n");
        assert_eq!(read(home), RulesMark::Listed(9));
        assert_eq!(write(home, "remove"), Some(0));
        assert_eq!(read(home), RulesMark::None);
        assert_eq!(std::fs::read_dir(&claude).unwrap().count(), 0);
        // What a host says is taken whole or not at all.
        for told in [
            &b"mark 5"[..],
            b"mark 5\nmark 6\n",
            b"note 5\n",
            b"mark \n",
            b"",
        ] {
            assert_eq!(parse_mark(told), RulesMark::NotKnown);
        }
        assert_eq!(parse_mark(b"mark none\n"), RulesMark::None);
        // One word for every login shell, and no name of its own.
        for script in [READ_MARK, WRITE_MARK] {
            assert!(!script.contains(['\n', '\'', '!']), "{script}");
            for name in [".claude", "settings.json", "hook-"] {
                assert!(!script.contains(name), "{name} in {script}");
            }
        }
    }
}
