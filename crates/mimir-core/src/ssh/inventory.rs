//! Everything of Mimir's on this host, asked with a script that changes
//! nothing, and the taking away of what a removal leaves beside the
//! settings file (finding M2 of the audit of the hooks on hosts,
//! 25 December 2026; [`crate::remote_hooks::inventory`]).
//!
//! Both scripts run over the connection that stands and never make one.
//! They are one word for every login shell: one line, no single quote and
//! no exclamation mark. Every name and path is a word of its own; nothing
//! the host says ever becomes part of a script.

use mimir_proto::HookSenderKind;

use super::{upload_directory, Most, SshHost};
use crate::host::{Host, HostError};
use crate::remote_hooks::inventory::{parse_found, BackupGoes, Clear, Found, MAX_SOCKETS};
use crate::remote_hooks::{
    old_socket_name, remote_directory, socket_name, CLAUDE_DIRECTORY, SETTINGS_FILE,
};

/// What every socket of Mimir's in its directory on a host is called at
/// its start ([`socket_name`]).
const SOCKET_PREFIX: &str = "hook-";

/// Whether somebody listens on the socket `$1`: `live`, `dead` (the connect
/// is refused: nobody ever will again) or `unknown`, by the program `$p` of
/// the kind `$k` (perl or python3, the sender of the host). One second at
/// most with perl, two with python3, and [`INVENTORY`] asks no further
/// socket once ten seconds are over (the rest is "unknown" and stays):
/// sockets whose listener takes nobody could hold the whole list past
/// Mimir's patience (finding HT-L1 of the review of 25 December 2026). A shell cannot connect to a socket, so without such a program
/// nothing is said. A connect that is taken is closed at once and sends
/// nothing.
macro_rules! live_on_host {
    () => {
        r##"live() { case $k in perl) "$p" -MSocket -MPOSIX=errno -MErrno=ECONNREFUSED -e "alarm 1; socket(my \$s, AF_UNIX, SOCK_STREAM, 0) or exit 0; print connect(\$s, sockaddr_un(\$ARGV[0])) ? q{live} : errno() == ECONNREFUSED ? q{dead} : q{unknown}" "$1" 2>/dev/null;; python3) "$p" -I -c "import errno, socket, sys; s = socket.socket(socket.AF_UNIX); s.settimeout(2); e = s.connect_ex(sys.argv[1]); print(\"live\" if e == 0 else \"dead\" if e == errno.ECONNREFUSED else \"unknown\", end=\"\")" "$1" 2>/dev/null;; esac; }; mine() { case $1 in "$x"*.sock) ;; *) return 1;; esac; [ -z "$(printf %s "$1" | tr -d "A-Za-z0-9._-")" ]; }; "##
    };
}

/// What [`parse_found`] reads. `$1` is Mimir's directory below the home,
/// `$2` that of Claude Code and `$3` its settings file, `$4` and `$5` the
/// names of this device's socket for this profile (today's and the earlier
/// one), `$6` and `$7` the kind and the path of the program that can
/// connect (`none` and `-` for none), `$8` the directory of what was
/// uploaded to be pasted, `$9` the start of the name of a socket of
/// Mimir's. It reads names line by line (a name with a blank in it is one
/// name, not two words that each look harmless; HT-L3) and asks whether
/// somebody listens; it writes, removes and follows nothing. Of Mimir's directory at most
/// [`MAX_SOCKETS`] names are looked at.
pub(super) const INVENTORY: &str = concat!(
    r##"PATH=/usr/local/bin:/usr/bin:/bin:$PATH; export PATH; cd -- "$HOME" || exit 125; set -f; unset TMUX TMUX_PANE; k=$6; p=$7; x=$9; q=$(date +%s 2>/dev/null); [ "$q" -gt 0 ] 2>/dev/null || q=0; "##,
    live_on_host!(),
    r##"d=./$1; if [ -L "$d" ]; then echo "directory link"; elif [ -d "$d" ]; then echo "directory yes"; n=0; ls -A -- "$d" 2>/dev/null | while IFS= read -r b; do n=$((n + 1)); if [ "$n" -gt 64 ]; then echo "more"; break; fi; s=$d/$b; if mine "$b" && [ -S "$s" ]; then :; else echo "other"; continue; fi; if [ -L "$s" ]; then echo "other"; continue; fi; if [ "$b" = "$4" ] || [ "$b" = "$5" ]; then echo "socket own $b"; continue; fi; e=$(date +%s 2>/dev/null); [ "$e" -gt 0 ] 2>/dev/null || e=$q; if [ "$((e - q))" -gt 10 ]; then l=unknown; else l=$(live "$s" </dev/null); fi; case $l in live|dead) ;; *) l=unknown;; esac; echo "socket $l $b"; done; else echo "directory no"; fi; c=./$2; if [ -L "$c" ]; then echo "claude link"; echo "temporary 0"; elif [ -d "$c" ]; then o=$(ls -A -- "$c" 2>/dev/null | while IFS= read -r b; do case $b in "$3"|"$3.mimir-backup"|"$3.mimir-rules"|".$3.mimir-"*) ;; *) echo 1; break;; esac; done); case $o in 1) ;; *) o=0;; esac; echo "claude yes $o"; echo "temporary $(find "$c" -maxdepth 1 -type d -name ".$3.mimir-*" 2>/dev/null | wc -l | tr -d " ")"; else echo "claude no"; echo "temporary 0"; fi; n=0; if command -v tmux >/dev/null 2>&1; then n=$(tmux -L @SERVER@ -f /dev/null list-sessions -F x 2>/dev/null | wc -l | tr -d " "); fi; echo "sessions $n"; u=0; if [ -L "./$8" ]; then :; elif [ -d "./$8" ]; then u=$(find "./$8" -maxdepth 1 -type f \( -name "paste-*" -o -name "drop-*" \) 2>/dev/null | wc -l | tr -d " "); fi; echo "uploads $u"; echo end"##
);

/// Takes away what a removal leaves beside the settings file. `$1` to `$3`
/// as for [`INVENTORY`]; `$4` says what becomes of the backup of the
/// settings (`same`: it goes if it is byte for byte the file; `always`;
/// `keep`), `$5` whether `~/.claude` goes if it is empty then (`claude`),
/// `$6` and `$7` are the program that can connect, `$8` the start of the
/// name of a socket of Mimir's; every further word names a socket in
/// Mimir's directory, which goes only if it is a socket with a name of
/// Mimir's and a connect to it is refused now. Nothing else is touched, no
/// link is followed, and it always ends with 0: what could not be taken
/// stays, and the next reading says so.
pub(super) const CLEAR: &str = concat!(
    r##"PATH=/usr/local/bin:/usr/bin:/bin:$PATH; export PATH; cd -- "$HOME" || exit 125; set -f; d=./$1; c=./$2; f=$c/$3; b=$f.mimir-backup; m=$4; g=$5; k=$6; p=$7; x=$8; shift 8; "##,
    live_on_host!(),
    r##"if [ -L "$d" ]; then :; else for n in "$@"; do mine "$n" || continue; s=$d/$n; if [ -L "$s" ]; then continue; fi; [ -S "$s" ] || continue; [ "$(live "$s")" = dead ] || continue; rm -f -- "$s"; done; fi; if [ -L "$c" ] || [ -L "$b" ]; then :; elif [ -f "$b" ] && [ -O "$b" ]; then case $m in always) rm -f -- "$b";; same) if [ -f "$f" ] && cmp -s -- "$b" "$f"; then rm -f -- "$b"; fi;; esac; fi; case $g in claude) if [ -L "$c" ]; then :; else rmdir -- "$c" 2>/dev/null; fi;; esac; exit 0"##
);

impl SshHost {
    /// The kind and the path of the program on the host that can connect to
    /// a socket, as words for a script: the sender, where the host has one.
    async fn connector(&self) -> (&'static str, String) {
        match self.hook_sender().await {
            Ok(Some(sender)) => (
                match sender.kind {
                    HookSenderKind::Perl => "perl",
                    HookSenderKind::Python3 => "python3",
                },
                sender.path,
            ),
            _ => ("none", "-".to_owned()),
        }
    }

    /// The names of this device's socket for this profile on the host:
    /// today's (empty without the id of the device) and the earlier one.
    fn own_sockets(&self) -> (String, String) {
        let own = self
            .serving
            .as_ref()
            .map(|serving| socket_name(&self.profile.id, &serving.device))
            .unwrap_or_default();
        (own, old_socket_name(&self.profile.id))
    }

    /// See `Host::hooks_inventory`.
    pub(super) async fn look_at_everything(&self) -> Result<Found, HostError> {
        let (kind, path) = self.connector().await;
        let (own, old) = self.own_sockets();
        let directory = remote_directory();
        let uploads = upload_directory();
        let words = [
            directory.as_str(),
            CLAUDE_DIRECTORY,
            SETTINGS_FILE,
            own.as_str(),
            old.as_str(),
            kind,
            path.as_str(),
            uploads.as_str(),
            SOCKET_PREFIX,
        ];
        // A line of at most a hundred bytes for each of the names looked
        // at, and a few lines around them.
        let most = Most::Whole(128 * (MAX_SOCKETS + 8));
        let told = self.side_within(INVENTORY, &words, None, most).await?;
        parse_found(&told).ok_or_else(|| {
            HostError::Invalid(
                "the host said something about what stands there that is no answer".to_owned(),
            )
        })
    }

    /// See `Host::clear_hooks_leftovers`.
    pub(super) async fn clear_leftovers(&self, clear: &Clear) -> Result<(), HostError> {
        if clear.is_nothing() {
            return Ok(());
        }
        let (kind, path) = self.connector().await;
        let directory = remote_directory();
        let backup = match clear.backup {
            BackupGoes::Keep => "keep",
            BackupGoes::IfSame => "same",
            BackupGoes::Always => "always",
        };
        let claude = if clear.claude_directory {
            "claude"
        } else {
            "keep"
        };
        let mut words = vec![
            directory.as_str(),
            CLAUDE_DIRECTORY,
            SETTINGS_FILE,
            backup,
            claude,
            kind,
            path.as_str(),
            SOCKET_PREFIX,
        ];
        words.extend(
            clear
                .dead_sockets
                .iter()
                .take(MAX_SOCKETS)
                .map(String::as_str),
        );
        // Once, over one connection: a second run finds what the first
        // took away gone, which is no failure.
        self.side_once(CLEAR, &words, None).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;
    use std::path::Path;
    use std::process::Stdio;

    use super::*;
    use crate::remote_hooks::inventory::{Place, SocketLife};

    const OWN: &str = "hook-0123456789abcdef-aaaaaaaaaaaaaaaa.sock";
    const DEAD: &str = "hook-0123456789abcdef-bbbbbbbbbbbbbbbb.sock";
    const LIVE: &str = "hook-fedcba9876543210-cccccccccccccccc.sock";

    /// A program of the machine of the test that can connect, if it has
    /// one: python3 or perl. Without one the tests that need it say so and
    /// end.
    fn connector() -> Option<(&'static str, &'static str)> {
        [
            ("python3", "/usr/bin/python3"),
            ("perl", "/usr/bin/perl"),
        ]
        .into_iter()
        .find(|(_, path)| Path::new(path).is_file())
    }

    /// Runs a script of this module as the host would, below a home made
    /// for the test, and gives back what it printed.
    fn run(home: &Path, script: &str, words: &[&str]) -> Vec<u8> {
        let script = script.replace("@SERVER@", "mimir-test-inventory");
        let told = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .arg("mimir")
            .args(words)
            .env("HOME", home)
            .env_remove("TMUX")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(told.status.code(), Some(0));
        told.stdout
    }

    fn inventory(home: &Path, kind: &str, path: &str) -> Found {
        let words = [
            ".mimir-rs",
            ".claude",
            "settings.json",
            OWN,
            "hook-0123456789abcdef.sock",
            kind,
            path,
            ".cache/mimir-rs/paste",
            SOCKET_PREFIX,
        ];
        parse_found(&run(home, INVENTORY, &words)).expect("an answer")
    }

    /// A socket nobody listens on any more: bound, and its listener closed
    /// (as `sshd` leaves the socket of a connection that ended).
    fn dead_socket(at: &Path) {
        drop(UnixListener::bind(at).unwrap());
        assert!(at.exists());
    }

    /// Finding M2. Guards [`INVENTORY`] and [`CLEAR`] as the host runs
    /// them: what stands there is told by kind, a socket somebody listens
    /// on is told from one nobody does, and only the dead one is taken.
    /// With the test `[ "$(live "$s")" = dead ] || continue` taken out of
    /// [`CLEAR`], the socket another Mimir listens on is removed and the
    /// assertion `live.exists()` fails.
    #[test]
    fn what_stands_on_a_host_is_told_and_only_what_nobody_uses_is_taken() {
        let Some((kind, path)) = connector() else {
            eprintln!("neither python3 nor perl: not run");
            return;
        };
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        // Nothing of Mimir's.
        let none = inventory(home, kind, path);
        assert_eq!(none.directory, Place::Missing);
        assert_eq!(none.claude, Place::Missing);
        assert_eq!((none.temporary, none.sessions, none.uploads), (0, 0, 0));

        let mimir = home.join(".mimir-rs");
        let claude = home.join(".claude");
        std::fs::create_dir(&mimir).unwrap();
        std::fs::create_dir(&claude).unwrap();
        dead_socket(&mimir.join(OWN));
        dead_socket(&mimir.join(DEAD));
        let live = mimir.join(LIVE);
        let _listener = UnixListener::bind(&live).unwrap();
        std::fs::write(mimir.join("notes.txt"), "the user's").unwrap();
        // A socket with a name that is not Mimir's is not asked.
        dead_socket(&mimir.join("agent.sock"));
        std::fs::write(claude.join("settings.json"), "{}").unwrap();
        std::fs::write(claude.join("settings.json.mimir-backup"), "{}").unwrap();
        std::fs::create_dir(claude.join(".settings.json.mimir-aaaaaaaaaa")).unwrap();
        let uploads = home.join(".cache/mimir-rs/paste");
        std::fs::create_dir_all(&uploads).unwrap();
        std::fs::write(uploads.join("paste-1.png"), "x").unwrap();
        std::fs::write(uploads.join("other.txt"), "x").unwrap();

        let mut found = inventory(home, kind, path);
        found.sockets.sort_by(|one, other| one.1.cmp(&other.1));
        assert_eq!(found.directory, Place::There);
        assert_eq!(
            found.sockets,
            [
                (SocketLife::Own, OWN.to_owned()),
                (SocketLife::Dead, DEAD.to_owned()),
                (SocketLife::Live, LIVE.to_owned()),
            ]
        );
        assert_eq!(found.others, 2);
        assert!(!found.more);
        assert_eq!(found.claude, Place::There);
        assert!(!found.claude_has_others);
        assert_eq!((found.temporary, found.uploads), (1, 1));
        // Without a program that can connect nothing is said of the others.
        let unasked = inventory(home, "none", "-");
        assert!(unasked
            .sockets
            .iter()
            .all(|(life, _)| matches!(life, SocketLife::Own | SocketLife::Unknown)));
        // Something of the user's in `~/.claude`: it is theirs. Also a file
        // whose name is made of names of Mimir's with a blank between them,
        // which read as words would pass for two of them (finding HT-L3 of
        // the review of 25 December 2026; with `for b in $(ls -A …)` back
        // in the script the second assertion fails).
        std::fs::write(claude.join("CLAUDE.md"), "x").unwrap();
        assert!(inventory(home, kind, path).claude_has_others);
        std::fs::remove_file(claude.join("CLAUDE.md")).unwrap();
        let two_names = claude.join("settings.json settings.json.mimir-backup");
        std::fs::write(&two_names, "x").unwrap();
        assert!(inventory(home, kind, path).claude_has_others);
        std::fs::remove_file(&two_names).unwrap();
        // Mimir's note about the rules is Mimir's.
        std::fs::write(claude.join("settings.json.mimir-rules"), "0\n").unwrap();
        assert!(!inventory(home, kind, path).claude_has_others);
        std::fs::remove_file(claude.join("settings.json.mimir-rules")).unwrap();

        // The removal: both others are named, only the dead one goes; the
        // backup equals the file and goes; `~/.claude` is not empty.
        let words = [
            ".mimir-rs",
            ".claude",
            "settings.json",
            "same",
            "claude",
            kind,
            path,
            SOCKET_PREFIX,
            DEAD,
            LIVE,
            "agent.sock",
            "../.claude/settings.json",
        ];
        run(home, CLEAR, &words);
        assert!(!mimir.join(DEAD).exists());
        assert!(live.exists());
        assert!(mimir.join("agent.sock").exists());
        assert!(mimir.join(OWN).exists());
        assert!(claude.join("settings.json").exists());
        assert!(!claude.join("settings.json.mimir-backup").exists());
        assert!(claude.is_dir());
        // A backup that differs from the file stays under `same`.
        std::fs::write(claude.join("settings.json.mimir-backup"), "{ }").unwrap();
        run(home, CLEAR, &words[..8]);
        assert!(claude.join("settings.json.mimir-backup").exists());
    }

    /// The scripts are one word for every login shell, and take every name
    /// as a word of their own (`the_scripts_about_hooks_take_every_path…`
    /// in `ssh.rs` holds the same for the others).
    #[test]
    fn the_scripts_are_one_word_and_name_nothing_themselves() {
        for script in [INVENTORY, CLEAR] {
            assert!(!script.contains(['\n', '\'', '!']), "{script}");
            for name in [".claude", "settings.json", ".mimir-rs", "hook-"] {
                assert!(!script.contains(name), "{name} in {script}");
            }
        }
        // The one that looks removes and writes nothing.
        for word in ["rm -", "rmdir", "mv -", "mkdir", " > ", ">|", "ln -"] {
            assert!(!INVENTORY.contains(word), "{word}");
        }
    }
}
