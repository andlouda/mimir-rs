//! The settings file of Claude Code on a host: read, and written only where
//! nobody but the user can change it (`docs/SPEC.md`, "Hooks über SSH";
//! findings R12, R33 and R35 of the seventh review).

use super::{invalid, Most, SshHost, LACKING, SSH_FAILED};
use crate::host::HostError;
use crate::only_mine::{only_mine_on_host, place_of_code};
use crate::remote_hooks::{
    parse_settings, HostFile, HostSettings, CLAUDE_DIRECTORY, SETTINGS_FILE,
};
use crate::settings_refused::SettingsRefused;

/// What [`parse_settings`] reads: the home, whether Claude Code is there,
/// then the file `$1/$2` below the home and its backup, each as
/// `<file|backup> <kind> <length>` and its bytes. Only a regular file is
/// read, and only up to 1 MiB; a pipe is never opened. The kind
/// `open-<part>-<why>` is a file of the user's that others can change, by
/// its own mode or by that of a directory above it, with the place and the
/// reason ([`crate::only_mine`], `place_of_kind`). A `~/.claude` of another
/// user is `foreign`, as the script that writes refuses it (49).
pub(super) const READ_SETTINGS: &str = concat!(
    r#"PATH=/usr/local/bin:/usr/bin:/bin:$PATH; export PATH; set -f; "#,
    only_mine_on_host!(),
    r#"cd -- "$HOME" || exit 125; printf "%s\n" "$HOME"; if command -v claude >/dev/null 2>&1 || [ -d "./$1" ]; then echo "claude yes"; else echo "claude no"; fi; show() { if [ -L "./$1" ]; then echo "$3 dirlink 0"; return 0; fi; f=./$1/$2; if [ -L "$f" ]; then k=link; elif [ -e "$f" ]; then k=file; else echo "$3 missing 0"; return 0; fi; if [ -f "$f" ]; then :; else echo "$3 $k-other 0"; return 0; fi; if [ -r "$f" ]; then :; else echo "$3 unreadable 0"; return 0; fi; if [ "$k" = file ]; then if [ -O "$f" ] && [ -O "./$1" ]; then if only_mine "$f"; then if only_mine "./$1"; then only_mine . above || k=open-above-$pw; else k=open-directory-$pw; fi; else k=open-file-$pw; fi; else k=foreign; fi; fi; n=$(wc -c < "$f" | tr -d " "); [ "$n" -ge 0 ] 2>/dev/null || { echo "$3 unreadable 0"; return 0; }; if [ "$n" -gt 1048576 ]; then echo "$3 large 0"; return 0; fi; echo "$3 $k $n"; head -c "$n" -- "$f"; }; show "$1" "$2" file; show "$1" "$2.mimir-backup" backup"#
);
/// Writes the file `$1/$2` below the home from what it reads: first the
/// file as it was read (`$3` bytes, or `none` for no file), then the new
/// one (`$4` bytes, or `delete` for none). Only if the file is still
/// exactly what was read (48 otherwise), no link (46), a regular file of
/// the user (47, 49). The file, its directory and the home must be writable
/// for nobody else, by the one rule of [`crate::only_mine`]: whoever writes
/// there can take the hooks out again or exchange the file. The exit code
/// then says which of the three it is and why (60 to 74,
/// `crate::only_mine::place_of_code`).
///
/// The new file is written in a directory beside it that `mktemp` makes,
/// with a name nobody can know before and for the user alone; nothing that
/// is there is written over (`set -C`). What comes in is stored whole and
/// taken apart after that: a `head` that reads ahead would take bytes of
/// the second file with the first. The new file keeps the mode of the old
/// one or is the user's alone, and is on the disk before it gets its name.
/// Right before the renames the file is compared once more: what was
/// written into it meanwhile is not lost (48). Then the old file becomes
/// the backup `$2.mimir-backup` beside it (a link there is replaced, not
/// followed), unless `$5` is `keep`: the old file has entries of Mimir's
/// then, and such a file never becomes the backup, whether or not there is
/// one (until 25 December 2026 it did where there was none, so that a
/// removal on a host Mimir had made the file on left Mimir's own file
/// behind as a backup; finding HT-M3 of the review of that day). The new
/// one is renamed into place. Without `cmp` or `mktemp` nothing is
/// written (45).
///
/// A file that is made anew is linked into place, not renamed: a file that
/// appeared there meanwhile (Claude Code making its settings) is never
/// written over (48; finding L1 of the audit of the hooks on hosts,
/// 25 December 2026). Where the home takes no hard links (some network and
/// FUSE mounts) it is written with the shell's own refusal to write over a
/// file (`set -C`), which holds the same (HT-L6). For a file that is there, the moment between the last
/// comparison and the rename stays: no shell can close it.
///
/// The script has a deadline of its own, [`WRITE_DEADLINE_SECONDS`] from
/// its start by the clock of the host, shorter than the patience of Mimir
/// (finding M6): once it has prepared everything it puts the marker
/// `commit` into its directory and looks at the clock, and past the
/// deadline it writes nothing (52). So a script that Mimir stopped waiting
/// for cannot write later on, and a directory with the marker says that one
/// may be writing right now ([`WRITE_PENDING`]). It never asks the whole
/// system to write its buffers out (`sync` without a file, which took
/// longer than Mimir waits on a loaded host): the new file is written out
/// only where `timeout` can end that after five seconds, and where it
/// cannot, the file is renamed without.
///
/// A script that was killed leaves its directory behind, with a copy of the
/// settings: the next one takes away those that are older than a day.
pub(super) const WRITE_SETTINGS: &str = concat!(
    r#"PATH=/usr/local/bin:/usr/bin:/bin:$PATH; export PATH; "#,
    only_mine_on_host!(),
    r#"no() { r=0; for w in everybody group access_list owner not_read; do if [ "$w" = "$pw" ]; then break; fi; r=$((r + 1)); done; if [ "$r" -gt 4 ]; then r=4; fi; exit $((60 + $1 * 5 + r)); }; cd -- "$HOME" || exit 125; umask 077; set -C -f; for c in cmp mktemp; do command -v "$c" >/dev/null 2>&1 || exit 45; done; s=$(date +%s 2>/dev/null); [ "$s" -gt 0 ] 2>/dev/null || exit 45; T=/usr/bin/timeout; [ -x "$T" ] || T=/bin/timeout; [ -x "$T" ] || T=; fs() { if [ -n "$T" ]; then "$T" 5 sync -- "$1" 2>/dev/null; fi; return 0; }; d=./$1; f=$d/$2; b=$f.mimir-backup; if [ -L "$d" ]; then exit 46; fi; if [ -e "$d" ]; then [ -d "$d" ] || exit 47; else mkdir -- "$d" || exit 1; fi; [ -O "$d" ] || exit 49; only_mine "$d" || no 1; only_mine . above || no 2; if [ -L "$f" ]; then exit 46; fi; case $3 in none) if [ -e "$f" ]; then exit 48; fi; o=0;; *) [ -f "$f" ] || exit 48; [ -O "$f" ] || exit 49; only_mine "$f" || no 0; o=$3;; esac; case $4 in delete) n=0;; *) n=$4;; esac; if [ -L "$b" ]; then rm -f -- "$b" || exit 1; elif [ -e "$b" ]; then [ -f "$b" ] || exit 47; fi; find "$d" -maxdepth 1 -type d -name ".$2.mimir-*" -mtime +0 -exec /bin/sh -c "rm -f -- \"\$1/in\" \"\$1/old\" \"\$1/new\" \"\$1/commit\"; rmdir -- \"\$1\"" mimir {} \; 2>/dev/null; t=$(mktemp -d "$d/.$2.mimir-XXXXXXXXXX") || exit 1; [ -d "$t" ] || exit 1; trap "rm -f -- \"\$t/in\" \"\$t/old\" \"\$t/new\" \"\$t/commit\"; rmdir -- \"\$t\"" EXIT; trap "exit 130" HUP INT TERM; cat > "$t/in" || exit 1; [ "$(wc -c < "$t/in" | tr -d " ")" = "$((o + n))" ] || exit 1; case $3 in none) ;; *) head -c "$o" < "$t/in" > "$t/old" || exit 1; [ "$(wc -c < "$t/old" | tr -d " ")" = "$o" ] || exit 1; cmp -s -- "$t/old" "$f" || exit 48;; esac; case $4 in delete) ;; *) case $3 in none) ;; *) cp -p -- "$f" "$t/new" || exit 1;; esac; tail -c "+$((o + 1))" < "$t/in" >| "$t/new" || exit 1; [ "$(wc -c < "$t/new" | tr -d " ")" = "$n" ] || exit 1; fs "$t/new";; esac; case $3 in none) ;; *) fs "$t/old";; esac; if [ -L "$d" ] || [ -L "$f" ]; then exit 46; fi; case $3 in none) if [ -e "$f" ]; then exit 48; fi;; *) cmp -s -- "$t/old" "$f" || exit 48;; esac; echo "$$" > "$t/commit" || exit 1; e=$(date +%s 2>/dev/null); [ "$e" -ge "$s" ] 2>/dev/null || exit 52; [ "$((e - s))" -lt 20 ] || exit 52; case $3 in none) ;; *) case $5 in keep) ;; *) mv -f -- "$t/old" "$b" || exit 1;; esac;; esac; case $4 in delete) rm -f -- "$f" || exit 1;; *) case $3 in none) ln -- "$t/new" "$f" 2>/dev/null || { if [ -e "$f" ] || [ -L "$f" ]; then exit 48; fi; cat "$t/new" > "$f" || exit 1; };; *) mv -f -- "$t/new" "$f" || exit 1;; esac;; esac; fs "$d"; exit 0"#
);

/// How long [`WRITE_SETTINGS`] gives itself before it writes nothing, in
/// seconds by the clock of the host: well below the patience of Mimir for a
/// script (`SIDE_PATIENCE`, 30 seconds). The number stands in the script.
pub(super) const WRITE_DEADLINE_SECONDS: u64 = 20;

/// How long Mimir goes on looking after a write whose end nobody heard:
/// a little longer than the script may take to reach its deadline, after
/// which it cannot write any more.
const UNHEARD_WAIT: std::time::Duration =
    std::time::Duration::from_secs(WRITE_DEADLINE_SECONDS + 1);
/// How long it waits between two looks.
const UNHEARD_STEP: std::time::Duration = std::time::Duration::from_secs(3);

/// How many directories of a write stand beside the file `$1/$2` below the
/// home that are younger than a day, and in how many of them a script is
/// at its last step right now: the marker `commit` holds the number of the
/// process that set it, and only one that still runs counts (a script that
/// was killed after its marker left "a write may be under way" standing for
/// a day; finding HT-L4 of the review of 25 December 2026). `pending
/// <directories> <writing>`; `pending ? ?` where the host cannot say (no
/// `find`, or one that fails): that is never "nothing pending" (HT-M5).
/// Reads only.
pub(super) const WRITE_PENDING: &str = r#"PATH=/usr/local/bin:/usr/bin:/bin:$PATH; export PATH; cd -- "$HOME" || exit 125; set -f; command -v find >/dev/null 2>&1 || { echo "pending ? ?"; exit 0; }; l=$(find "./$1" -maxdepth 1 -type d -name ".$2.mimir-*" -mtime -1 2>/dev/null) || { echo "pending ? ?"; exit 0; }; n=0; c=0; for t in $l; do n=$((n + 1)); p=$(cat "$t/commit" 2>/dev/null); if [ -n "$p" ] && [ -z "$(printf %s "$p" | tr -d 0123456789)" ] && kill -0 "$p" 2>/dev/null; then c=$((c + 1)); fi; done; echo "pending $n $c""#;

/// What stands beside the settings file of a host of writes that did not
/// end ([`WRITE_PENDING`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pending {
    /// Directories of a write, younger than a day.
    pub(crate) directories: u32,
    /// Those of them whose script has reached its last step.
    pub(crate) committing: u32,
}

/// What [`WRITE_PENDING`] printed; `None` for anything else.
pub(crate) fn parse_pending(told: &[u8]) -> Option<Pending> {
    let text = std::str::from_utf8(told).ok()?;
    let mut words = text.strip_suffix('\n')?.split(' ');
    if words.next()? != "pending" {
        return None;
    }
    let mut number = || -> Option<u32> {
        let word = words.next()?;
        if word.is_empty() || word.len() > 6 || !word.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        word.parse().ok()
    };
    let (directories, committing) = (number()?, number()?);
    if words.next().is_some() || committing > directories {
        return None;
    }
    Some(Pending {
        directories,
        committing,
    })
}

/// The exit code of [`WRITE_SETTINGS`] for a file that changed since it
/// was read.
const CHANGED: i32 = 48;

/// What an exit code of [`WRITE_SETTINGS`] says; each of them left the file
/// as it was. `None` for the failure of `ssh` itself, which says nothing.
fn refusal(code: i32) -> Option<SettingsRefused> {
    if let Some(place) = place_of_code(code) {
        return Some(SettingsRefused::OpenToOthers(place));
    }
    Some(match code {
        SSH_FAILED => return None,
        46 => SettingsRefused::Link,
        47 => SettingsRefused::NotPlain,
        CHANGED => SettingsRefused::Changed,
        49 => SettingsRefused::Foreign,
        LACKING => SettingsRefused::ToolsMissing,
        // Ended by a signal, at any point.
        code if !(0..=128).contains(&code) => return None,
        _ => SettingsRefused::NotWritten,
    })
}

/// What became of a write whose end nobody heard, from the file as it is
/// now.
fn found_after(
    now: &HostFile,
    before: Option<&[u8]>,
    after: Option<&[u8]>,
) -> Result<(), SettingsRefused> {
    let is = |wanted: Option<&[u8]>| match (now, wanted) {
        (HostFile::Missing, None) => true,
        (HostFile::Regular(bytes), Some(wanted)) => bytes == wanted,
        _ => false,
    };
    if is(after) {
        Ok(())
    } else if is(before) {
        Err(SettingsRefused::NotWritten)
    } else {
        Err(SettingsRefused::NotKnown)
    }
}

/// What Mimir says of a write whose end nobody heard, at one look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unheard {
    /// It is said: the write happened (`Ok`), did not and cannot any more,
    /// or cannot be told.
    Said(Result<(), SettingsRefused>),
    /// The script may still be at work: look again.
    LookAgain,
}

/// [`found_after`] with what stands beside the file (finding M6 of the
/// audit of the hooks on hosts, 25 December 2026): a file that is still the
/// old one says "not written" only where no script can write it any more.
/// That is so where no directory of a write is left, and, once the deadline
/// of the script is over (`waited_out`), where none of them has the marker
/// its script sets before it looks at the clock and still runs. A
/// directory with such a marker may be writing: "not known". What cannot
/// be asked of the host is not known either. Before the deadline is over
/// nothing is "not written", also where no directory is seen: a script
/// that was started late may not have made its directory yet (finding
/// HT-M5 of the review of 25 December 2026).
fn unheard(
    now: &HostFile,
    before: Option<&[u8]>,
    after: Option<&[u8]>,
    pending: Option<Pending>,
    waited_out: bool,
) -> Unheard {
    match found_after(now, before, after) {
        Err(SettingsRefused::NotWritten) => match pending {
            _ if !waited_out => Unheard::LookAgain,
            Some(pending) if pending.committing == 0 => {
                Unheard::Said(Err(SettingsRefused::NotWritten))
            }
            _ => Unheard::Said(Err(SettingsRefused::NotKnown)),
        },
        said => Unheard::Said(said),
    }
}

impl SshHost {
    /// See `Host::read_claude_settings`.
    pub(super) async fn read_settings(&self) -> Result<HostSettings, HostError> {
        // The file and its backup, each at most a settings file, and a few
        // lines around them.
        let limit = usize::try_from(crate::claude_hooks::MAX_FILE_BYTES).unwrap_or(1 << 20);
        let most = Most::Whole(2 * limit + 8192);
        let words = [CLAUDE_DIRECTORY, SETTINGS_FILE];
        let told = self.side_within(READ_SETTINGS, &words, None, most).await?;
        parse_settings(&told)
            .ok_or_else(|| invalid("the host said something about its settings that is no answer"))
    }

    /// See `Host::write_claude_settings`. The script runs once. Where nobody
    /// heard how it ended, the file is read again and says what happened: a
    /// second run would find the file changed, by the first.
    pub(super) async fn write_settings(
        &self,
        before: Option<&[u8]>,
        after: Option<&[u8]>,
    ) -> Result<(), HostError> {
        if before.is_none() && after.is_none() {
            return Ok(());
        }
        let old = before.map_or_else(|| "none".to_owned(), |bytes| bytes.len().to_string());
        let new = after.map_or_else(|| "delete".to_owned(), |bytes| bytes.len().to_string());
        let mut input = Vec::new();
        input.extend_from_slice(before.unwrap_or_default());
        input.extend_from_slice(after.unwrap_or_default());
        // The backup is the file as it was before Mimir: a file that has
        // entries of Mimir's never takes its place.
        let ours = before.is_some_and(crate::claude_hooks::has_entries_of_mimir);
        let backup = if ours { "keep" } else { "replace" };
        let words = [
            CLAUDE_DIRECTORY,
            SETTINGS_FILE,
            old.as_str(),
            new.as_str(),
            backup,
        ];
        // Nothing ran without a connection, and nothing was written.
        if !self.any_stands().await {
            return Err(HostError::NotConnected);
        }
        let refused = match self.side_once(WRITE_SETTINGS, &words, Some(input)).await {
            Ok(_) => return Ok(()),
            Err(HostError::Failed(code)) => refusal(code),
            Err(_) => None,
        };
        let refused = match refused {
            Some(refused) => refused,
            None => match self.unheard_write(before, after).await {
                Ok(()) => return Ok(()),
                Err(refused) => refused,
            },
        };
        Err(HostError::Settings(refused))
    }

    /// What became of a write whose end nobody heard: the file is read
    /// again, with what stands beside it, until it says so or the script
    /// cannot write any more ([`unheard`]).
    async fn unheard_write(
        &self,
        before: Option<&[u8]>,
        after: Option<&[u8]>,
    ) -> Result<(), SettingsRefused> {
        let began = std::time::Instant::now();
        loop {
            let waited_out = began.elapsed() >= UNHEARD_WAIT;
            let Ok(now) = self.read_settings().await else {
                return Err(SettingsRefused::NotKnown);
            };
            let pending = self.write_pending().await;
            match unheard(&now.file, before, after, pending, waited_out) {
                Unheard::Said(said) => return said,
                Unheard::LookAgain => tokio::time::sleep(UNHEARD_STEP).await,
            }
        }
    }

    /// What stands beside the settings file of the host of writes that did
    /// not end; `None` where the host did not say.
    pub(crate) async fn write_pending(&self) -> Option<Pending> {
        let words = [CLAUDE_DIRECTORY, SETTINGS_FILE];
        let told = self
            .side_within(WRITE_PENDING, &words, None, Most::Whole(64))
            .await
            .ok()?;
        parse_pending(&told)
    }
}

#[cfg(test)]
#[path = "host_settings_tests.rs"]
mod tests;
