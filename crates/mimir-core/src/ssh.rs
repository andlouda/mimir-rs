//! A host reached with the system's OpenSSH.
//!
//! One login makes a connection that everything else shares (OpenSSH's
//! ControlMaster): the shells of the panes, and beside them a side channel
//! for commands and files. A connection is only ever made in a terminal,
//! where the user sees what `ssh` asks: the question about an unknown host
//! key, a passphrase, a password. Nothing else logs in by itself or asks:
//! not the side channel, not the shell of a pane, not tmux. Every such call
//! is built by `SshHost::riding`; without the shared connection it fails at
//! once.
//!
//! The user's own SSH configuration applies, as the specification wants
//! it. What a profile says goes on the command line and comes first. The
//! tests give the client files of their own instead (`SshClient`).
//!
//! Nothing here keeps or sees a secret: what the user types into the
//! terminal goes to `ssh` and nowhere else.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use mimir_proto::ssh::{
    ConnectFailure, HostKeyWeakness, KeyToldBy, SshAuth, SshJump, SshProfile, SshPurpose, SshShell,
};
use mimir_proto::{
    forward_problem, Exit, ForwardProblem, HostHooksForward, HostHooksProblem, PortForward,
    RecordLevel, FORWARD_BIND, MAX_FORWARDS_PER_PROFILE,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, Mutex};
use tokio::time::timeout;

use crate::askpass::{Asks, Hop, Ticket};
use crate::handed_key::{Attempt, KeyPlace, KeyTicket, Way};
use crate::host::{
    directory_text, listing, plain_name, process_number, remote_text, Answer, Capabilities,
    FileInfo, HomePath, HooksState, Host, HostError, Session, SessionDetails, SessionSpec,
    MAX_DIRECTORY_BYTES, MAX_FILE_END_BYTES, MAX_LISTED_FILES, MAX_LISTING_BYTES,
};
use crate::key_login::{KeyHeld, KeyLogin};
use crate::other_keys::{offered_keys, LogReading, LoginLog, PrivateConfig};
use crate::pane::Backend;
use crate::pane_mark::{marked_root_in, PaneMark, MAX_MARKED_LISTING};
use crate::pty::{Pty, PtyCommand, PtyEvent, PtySize};
use crate::remote_hooks::{
    self, old_socket_name, parse_sender, parse_settings, socket_name, usable_in_forward,
    HookSender, HookServing, HostSettings, RemoteHookServer, CLAUDE_DIRECTORY,
    MAX_SOCKET_PATH as MAX_HOOK_SOCKET_PATH, SETTINGS_FILE,
};
use crate::sessions_on_host::parse_session_details;
use crate::spawn;

use crate::shell_history::before_shell;
use crate::ssh_keys::RuntimeDir;
use crate::tmux::{check_session, ServerGate, Tmux, TmuxCommand, TmuxError};
use mimir_proto::ssh::{
    AcceptedKey, KeyLoginProblem, OnlyChosenBlocked, OtherKeysAnswer, SshLogin,
};

mod own_connection;

use own_connection::{OwnConnection, NO_CONNECTION};

/// Seconds `ssh` waits for a host to answer.
const CONNECT_TIMEOUT: &str = "10";
/// Seconds between two signs of life over a quiet connection, and how many
/// may stay unanswered before the connection counts as lost.
const ALIVE_INTERVAL: &str = "15";
const ALIVE_COUNT: &str = "2";
/// Seconds the shared connection stays after its last user left. Short, so
/// that a connection nobody uses does not stay open behind the user's back.
const PERSIST: &str = "60";
/// How long an answer about the forwarding of the user's agent holds.
const FORWARD_INTERVAL: Duration = Duration::from_secs(300);
/// How long a question about the shared connection may take.
const CHECK_PATIENCE: Duration = Duration::from_secs(5);
/// How long a command or a file over the side channel may take.
const SIDE_PATIENCE: Duration = Duration::from_secs(30);
/// How long a host gets to take the socket of the hooks away before its
/// connection is ended all the same.
const LAST_WORDS_PATIENCE: Duration = Duration::from_secs(2);
/// The longest path `ssh` takes for the socket of a shared connection. A
/// Unix socket has room for 107 bytes, and `ssh` makes the socket under a
/// longer name first (probe 9: 90 bytes work, 91 do not).
pub const MAX_SOCKET_PATH: usize = 90;
/// The most a command or a file may give back.
pub const MAX_OUTPUT: usize = 1 << 20;
/// The largest file that is put on a host.
pub const MAX_UPLOAD: u64 = 32 << 20;
/// The exit code of `ssh` when it failed itself, not the command.
const SSH_FAILED: i32 = 255;
/// The options every `ssh` starts with that rides on a shared connection
/// ([`SshHost::riding`]): never the one that makes a connection, no way to
/// the host but the shared connection (`ProxyCommand` is a program that
/// fails, so without the master `ssh` reaches nothing and offers no key),
/// and never a question. `ssh` takes the first value of an option, so
/// these stand before everything else.
pub(crate) const RIDING: [&str; 6] = [
    "-o",
    "ControlMaster=no",
    "-o",
    "ProxyCommand=false",
    "-o",
    "BatchMode=yes",
];
/// Mimir's words in a pane on a host whose shared connection is gone: the
/// pane does not log in again behind the user's back
/// (`docs/SPEC.md`, "Nur die Anmeldung meldet sich an").
pub(crate) const MASTER_GONE: &str = "the connection to the host is gone, and Mimir does not \
     log in again by itself: open the pane again to log in";

/// The failure of a session that would ride on a connection that is gone.
fn master_gone() -> HostError {
    HostError::Spawn(MASTER_GONE.to_owned())
}
/// Starts the program that is named behind it with an environment made
/// anew: only what the system and Mimir set (who, where, which terminal,
/// the connection, tmux) and a search path of the system's own places.
///
/// `sshd` hands every command to the user's login shell, and a bash that
/// is started that way may read `~/.bashrc` before the command runs; what
/// such a file exported would reach a shell that is to have nothing of
/// the host's settings through its environment. The mark of a pane
/// without a session ([`crate::pane_mark`]) is Mimir's and stays, and so
/// does the socket of the hooks ([`crate::remote_hooks`]).
const FRESH_ENVIRONMENT: &str = r#"for name in MIMIR_PANE_MARK MIMIR_HOOK_SOCKET XDG_RUNTIME_DIR SSH_AUTH_SOCK SSH_TTY SSH_CLIENT SSH_CONNECTION TERM_PROGRAM_VERSION TERM_PROGRAM COLORTERM TMUX_TMPDIR TMUX_PANE TMUX TZ LC_CTYPE LC_ALL LANG TERM SHELL LOGNAME USER HOME; do eval "[ -n \"\${$name+set}\" ] && set -- \"$name=\$$name\" \"\$@\""; done; exec env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin "$@""#;
/// The user's shell on the host, started so that it reads none of the
/// settings files there. A shell Mimir does not know how to start without
/// its files gives way to `/bin/sh`, which reads none without `ENV`.
const CLEAN_SHELL: &str = r#"shell=${SHELL:-/bin/sh}; case "${shell##*/}" in bash) exec "$shell" --noprofile --norc -i;; zsh) exec "$shell" -f -i;; fish) exec "$shell" --no-config -i;; *) exec /bin/sh -i;; esac"#;
/// The user's shell on the host as a login shell, as `sshd` starts one:
/// for a shell that has to start without a history file
/// ([`before_shell`]).
const LOGIN_SHELL: &str = r#"exec "${SHELL:-/bin/sh}" -l"#;
/// The most a file with the user's own shell settings may hold.
pub const MAX_SHELL_SETTINGS: usize = 64 << 10;
/// What a shell that is to have the user's own settings says when its
/// terminal is ready to take them: a sequence no program sends, taken out
/// of what the pane shows.
const SETTINGS_READY: &[u8] = b"\x1b]mimir;settings\x07";
/// How often Mimir looks whether the `ssh` of such a shell hands every byte
/// on as it is.
const SETTINGS_PAUSE: Duration = Duration::from_millis(10);
/// bash with the user's own settings in the place of all others. They come
/// as the first `$1` bytes over the terminal, which shows none of them and
/// changes none (`stty raw -echo`) and is as it was before the shell
/// starts. The shell reads them from a pipe that is fed by a builtin: they
/// stand in no command line, neither on the host nor here, and no file is
/// made.
const OWN_SHELL: &str = r#"old=$(stty -g) && stty raw -echo && printf "\033]mimir;settings\007" && own=$(head -c "$1"; echo x) && stty "$old" || exit 1; exec bash --noprofile --rcfile <(printf %s "${own%x}") -i"#;
/// The same in a tmux session, where the settings wait in a buffer of
/// Mimir's tmux server: the shell reads them from there, takes them away,
/// and lets the server end again when its last session has ended.
const OWN_SHELL_IN_TMUX: &str = r#"exec bash --noprofile --rcfile <(tmux show-buffer -b "mimir-rc-$1" 2>/dev/null; tmux delete-buffer -b "mimir-rc-$1" 2>/dev/null; tmux set-option -s exit-empty on) -i"#;
/// Starts Mimir's tmux server if it does not run, tells it to stay
/// although it has no session yet, and puts what it reads into the buffer
/// for the settings of a session: in no command line of the host.
const SETTINGS_LOAD: &str = r#"unset TMUX TMUX_PANE; exec tmux -L @SERVER@ -f /dev/null start-server \; set-option -s exit-empty off \; load-buffer -b "mimir-rc-$1" -"#;
/// Lets the server end when it is empty and takes the settings of a
/// session away again.
const SETTINGS_DROP: &str = r#"unset TMUX TMUX_PANE; exec tmux -L @SERVER@ -f /dev/null set-option -s exit-empty on \; delete-buffer -b "mimir-rc-$1""#;
/// How many sessions that stay Mimir puts on one shared connection. An SSH
/// server allows ten on a connection unless its owner says otherwise
/// (`MaxSessions`); two are left for what is asked beside the panes.
const PANES_PER_CONNECTION: usize = 8;
/// How many shared connections one host can have.
const MAX_CONNECTIONS: usize = 100;
/// A session that says that it is there and then waits to be let go: with
/// it Mimir finds out how much room a connection has.
const HOLD: &str = r#"echo held; read rest"#;

/// Starts the words after it with the hangup signal ignored.
const IGNORE_HANGUP: &str = r#"trap "" HUP; exec "$@""#;
/// Runs the words after it as a command, at home.
const RUN: &str = r#"cd -- "$HOME" 2>/dev/null; exec "$@""#;
/// The directory of the sockets of shared connections in the runtime
/// directory of an instance.
pub const CONTROL_DIRECTORY: &str = "ssh";
/// Writes what it is given into the file `$1`, for its owner only, and
/// shows it under its name only when it is complete.
/// It prints the whole path of the file, as a program anywhere on the
/// host needs it.
const UPLOAD: &str = r#"cd -- "$HOME" || exit 125; umask 077; directory=$(dirname -- "$1") && mkdir -p -- "$directory" && cat > "$1.part" && mv -f -- "$1.part" "$1" || { rm -f -- "$1.part"; exit 1; }; case "$1" in /*) printf %s "$1";; *) printf %s "$HOME/$1";; esac"#;
/// Where pictures and dropped files go on a host, below its home.
pub fn upload_directory() -> String {
    crate::instance::current().host_upload_directory()
}
/// Removes what Mimir put into that directory more than a week ago: files
/// with the names it gives, directly in it, and nothing else.
const SWEEP: &str = r#"cd -- "$HOME" || exit 125; [ -d "$1" ] || exit 0; find "$1" -maxdepth 1 -type f \( -name 'paste-*' -o -name 'drop-*' \) -mtime +7 -exec rm -f -- {} +"#;
/// Gives back the file `$1`.
const READ: &str = r#"cd -- "$HOME" || exit 125; exec cat -- "$1""#;
/// Starts the words after `$1` in the directory `$1`, or where the login
/// put them if that is empty.
const START: &str = r#"if [ -n "$1" ]; then cd -- "$1" || exit 125; fi; shift; exec "$@""#;
/// What the host has of the programs Mimir asks beside the sessions, in
/// one question: a line that says whether its processes can be listed
/// (`ps` or `none`), then what its tmux calls itself, if it has one.
const INSTALLED: &str = r#"if command -v ps >/dev/null 2>&1; then echo ps; else echo none; fi; command -v tmux >/dev/null 2>&1 && exec tmux -V; exit 0"#;

/// The oldest tmux that sessions are kept in: the first that can hold
/// output back for a client that does not keep up (probe 5). An older one
/// is not used at all, rather than used without that limit.
const OLDEST_TMUX: (u32, u32) = (3, 2);

/// Whether a tmux that answers `tmux -V` with this can keep Mimir's
/// sessions. A version that cannot be read counts as too old.
pub(crate) fn tmux_keeps_sessions(answer: &str) -> bool {
    let Some(version) = answer.trim().strip_prefix("tmux ") else {
        return false;
    };
    // A build on the way to a version calls itself `next-3.4`.
    let version = version.strip_prefix("next-").unwrap_or(version);
    let Some((major, minor)) = version.split_once('.') else {
        return false;
    };
    // The second number may have a letter after it, as in `3.2a`.
    let digits = minor
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(minor.len());
    if major.is_empty() || !major.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    match (major.parse::<u32>(), minor[..digits].parse::<u32>()) {
        (Ok(major), Ok(minor)) => (major, minor) >= OLDEST_TMUX,
        _ => false,
    }
}
/// The sessions on Mimir's own tmux server on the host. A server that
/// does not run has none.
const SESSIONS: &str = r##"unset TMUX TMUX_PANE; exec tmux -L @SERVER@ -f /dev/null list-sessions -F "#{session_name}" 2>/dev/null"##;
/// The clock of the host in seconds since 1970, then for each pane on
/// Mimir's own tmux server on the host the name of its session, when the
/// session was made, the first process of the pane and how many clients
/// are attached to the session, `|` between them. Only names tmux checked
/// and numbers: no field that a program on the host chooses (such as the
/// command of a pane, which may hold a line break, or the directory of a
/// pane, which may hold `|` as well; that is asked of each process on its
/// own, [`WORKING_DIRECTORY`]). No tmux server there: tmux says no, and
/// there is nothing to tell of.
const SESSION_DETAILS: &str = r##"unset TMUX TMUX_PANE; command -v tmux >/dev/null 2>&1 || exit 45; date +%s || exit 45; exec tmux -L @SERVER@ -f /dev/null list-panes -a -F "#{session_name}|#{session_created}|#{pane_pid}|#{session_attached}" 2>/dev/null"##;
/// Ends the session `$1` on that server, this one and no other whose name
/// starts like it.
const END_SESSION: &str =
    r#"unset TMUX TMUX_PANE; exec tmux -L @SERVER@ -f /dev/null kill-session -t "=$1" 2>/dev/null"#;
/// Starts the user's shell in the directory `$1`.
const SHELL_IN: &str = r#"cd -- "$1" || exit 125; exec "${SHELL:-/bin/sh}" -l"#;
/// Puts the mark `$1` of a pane without a session into the environment and
/// starts the words after `$2` in the directory `$2`, or where the login
/// put them if that is empty. The mark is 32 hexadecimal digits that were
/// checked before; it is a word of its own, never part of the script.
const MARKED_START: &str = r#"MIMIR_PANE_MARK=$1; export MIMIR_PANE_MARK; shift; if [ -n "$1" ]; then cd -- "$1" || exit 125; fi; shift; exec "$@""#;
/// Puts the mark `$1` into the environment and starts the user's shell as a
/// login shell, in the directory `$2` if that is not empty.
const MARKED_SHELL: &str = r#"MIMIR_PANE_MARK=$1; export MIMIR_PANE_MARK; if [ -n "$2" ]; then cd -- "$2" || exit 125; fi; exec "${SHELL:-/bin/sh}" -l"#;
/// [`MARKED_START`] with the socket of the hooks `$2` in the environment as
/// well ([`crate::remote_hooks`]); the directory and the words follow it.
const HOOKED_START: &str = r#"MIMIR_PANE_MARK=$1; MIMIR_HOOK_SOCKET=$2; export MIMIR_PANE_MARK MIMIR_HOOK_SOCKET; shift 2; if [ -n "$1" ]; then cd -- "$1" || exit 125; fi; shift; exec "$@""#;
/// [`MARKED_SHELL`] with the socket of the hooks `$2`; the directory is `$3`.
const HOOKED_SHELL: &str = r#"MIMIR_PANE_MARK=$1; MIMIR_HOOK_SOCKET=$2; export MIMIR_PANE_MARK MIMIR_HOOK_SOCKET; if [ -n "$3" ]; then cd -- "$3" || exit 125; fi; exec "${SHELL:-/bin/sh}" -l"#;
/// Where the scripts about the hooks look for programs first: the places
/// of the system, whatever the login put on the search path.
///
/// The scripts below are about the hooks of Claude Code on the host
/// ([`crate::remote_hooks`]). Every name and every path is a word of its
/// own, never part of a script; they are one line without a single quote
/// in them where the login shell could see one, and without an
/// exclamation mark.
///
/// Which sender the host has: `perl` with `IO::Socket::UNIX`, else
/// `python3`, each looked for in the places of the system first, then on
/// the search path. One line, `perl <path>` or `python3 <path>`, or
/// nothing.
const HOOK_SENDER: &str = r#"PATH=/usr/local/bin:/usr/bin:/bin:$PATH; export PATH; for p in /usr/bin/perl /bin/perl /usr/local/bin/perl "$(command -v perl 2>/dev/null)"; do if [ -n "$p" ] && [ -f "$p" ] && [ -x "$p" ] && "$p" -MIO::Socket::UNIX -e 1 >/dev/null 2>&1; then printf "perl %s\n" "$p"; exit 0; fi; done; for p in /usr/bin/python3 /bin/python3 /usr/local/bin/python3 "$(command -v python3 2>/dev/null)"; do if [ -n "$p" ] && [ -f "$p" ] && [ -x "$p" ] && "$p" -I -c "import socket; socket.AF_UNIX" >/dev/null 2>&1; then printf "python3 %s\n" "$p"; exit 0; fi; done; exit 0"#;
/// Which checker the host has for the checking hook ("Hooks prüfen
/// (PreToolUse)"): `perl` with `IO::Socket::UNIX` and `JSON::PP`, else
/// `python3` with `json` and the built-in `_signal` (the checker arms its
/// alarm with it before anything else), looked for as the sender is. One line, `perl
/// <path>` or `python3 <path>`, or nothing.
const HOOK_CHECKER: &str = r#"PATH=/usr/local/bin:/usr/bin:/bin:$PATH; export PATH; for p in /usr/bin/perl /bin/perl /usr/local/bin/perl "$(command -v perl 2>/dev/null)"; do if [ -n "$p" ] && [ -f "$p" ] && [ -x "$p" ] && "$p" -MIO::Socket::UNIX -MJSON::PP -e 1 >/dev/null 2>&1; then printf "perl %s\n" "$p"; exit 0; fi; done; for p in /usr/bin/python3 /bin/python3 /usr/local/bin/python3 "$(command -v python3 2>/dev/null)"; do if [ -n "$p" ] && [ -f "$p" ] && [ -x "$p" ] && "$p" -I -c "import _signal, json, socket; socket.AF_UNIX" >/dev/null 2>&1; then printf "python3 %s\n" "$p"; exit 0; fi; done; exit 0"#;
/// Whether the deadline of the shell around the checking hook
/// (`crate::guard::CHECK_SHELL`) works on the host: the same `timeout` at
/// the same two places, never from `PATH`, run as the shell runs it with
/// `true` (finding N11 of the fourth review: an old busybox `timeout`
/// without `-k` made every checked call ask without a word). One line:
/// `works`, `refused` (it is there and fails) or `missing` (none there:
/// the shell runs the checker without it).
pub(crate) const HOOK_DEADLINE: &str = r#"T=/usr/bin/timeout; [ -x "$T" ] || T=/bin/timeout; if [ -x "$T" ]; then if "$T" -k 2 5 true >/dev/null 2>&1; then echo works; else echo refused; fi; else echo missing; fi; exit 0"#;

/// Whether what [`HOOK_DEADLINE`] printed says that the host's `timeout`
/// fails as the shell around the checker runs it. Anything but the one
/// word `refused` is not: a host that says something else has not shown
/// that it fails, and the page does not claim it.
pub(crate) fn deadline_refused(told: &[u8]) -> bool {
    told == b"refused\n"
}

/// The index of a level of the record in `RecordLevel::ALL`, as a host
/// keeps it.
fn level_index(level: RecordLevel) -> u8 {
    match level {
        RecordLevel::Off => 0,
        RecordLevel::Actions => 1,
        RecordLevel::Prompts => 2,
    }
}

/// Makes the directory `$1` below the home for the sockets, for the user
/// alone, and takes away an old socket `$2` in it, which `sshd` cannot
/// replace. The directory must be no link (46), a directory (47), the
/// user's own (49) and closed to everyone else (50); at the place of the
/// socket only a socket is removed (51 for anything else). Prints the home.
const PREPARE_HOOK_SOCKET: &str = r#"PATH=/usr/local/bin:/usr/bin:/bin:$PATH; export PATH; cd -- "$HOME" || exit 125; umask 077; d=./$1; if [ -L "$d" ]; then exit 46; fi; if [ -e "$d" ]; then [ -d "$d" ] || exit 47; else mkdir -- "$d" || exit 1; fi; [ -O "$d" ] || exit 49; case $(LC_ALL=C ls -ld -- "$d") in "drwx------ "*|"drwx------. "*) ;; *) exit 50;; esac; s=$d/$2; if [ -L "$s" ]; then exit 51; fi; if [ -e "$s" ]; then [ -S "$s" ] || exit 51; rm -f -- "$s" || exit 1; fi; printf "%s\n" "$HOME""#;
/// Takes the sockets `$2` and `$4` (either may be empty) out of the
/// directory `$1` below the home, each only if it is a socket, and with `$3`
/// = `dir` the directory too if nothing else is in it: a socket of another
/// device keeps it. Nothing else is touched, and a link is not followed.
const REMOVE_HOOK_SOCKET: &str = r#"PATH=/usr/local/bin:/usr/bin:/bin:$PATH; export PATH; cd -- "$HOME" || exit 125; d=./$1; if [ -L "$d" ]; then exit 0; fi; for n in "$2" "$4"; do [ -n "$n" ] || continue; s=$d/$n; if [ -L "$s" ]; then :; elif [ -S "$s" ]; then rm -f -- "$s"; fi; done; case $3 in dir) rmdir -- "$d" 2>/dev/null;; esac; exit 0"#;
/// Whether the absolute path `$1` on the host is a socket (and no link to
/// one): 0 if it is, [`NOT_THERE`] if not. Prints which one it is: device,
/// number and the time of its last change, or its number alone where `stat`
/// takes no format; nothing where the host can say neither. The number
/// alone may be given to the next file at once.
const CHECK_HOOK_SOCKET: &str = r#"PATH=/usr/local/bin:/usr/bin:/bin:$PATH; export PATH; if [ -L "$1" ]; then exit 44; fi; [ -S "$1" ] || exit 44; TZ=UTC0 LC_ALL=C stat -c "%d %i %z" -- "$1" 2>/dev/null || ls -di -- "$1" 2>/dev/null || :"#;
/// What `crate::remote_hooks::parse_settings` reads: the home, whether
/// Claude Code is there, then the file `$1/$2` below the home and its
/// backup, each as `<file|backup> <kind> <length>` and its bytes. Only a
/// regular file is read, and only up to 1 MiB; a pipe is never opened.
const READ_SETTINGS: &str = r#"PATH=/usr/local/bin:/usr/bin:/bin:$PATH; export PATH; cd -- "$HOME" || exit 125; printf "%s\n" "$HOME"; if command -v claude >/dev/null 2>&1 || [ -d "./$1" ]; then echo "claude yes"; else echo "claude no"; fi; show() { if [ -L "./$1" ]; then echo "$3 dirlink 0"; return 0; fi; f=./$1/$2; if [ -L "$f" ]; then k=link; elif [ -e "$f" ]; then k=file; else echo "$3 missing 0"; return 0; fi; if [ -f "$f" ]; then :; else echo "$3 $k-other 0"; return 0; fi; if [ -r "$f" ]; then :; else echo "$3 unreadable 0"; return 0; fi; if [ "$k" = file ]; then [ -O "$f" ] || k=foreign; fi; n=$(wc -c < "$f" | tr -d " "); [ "$n" -ge 0 ] 2>/dev/null || { echo "$3 unreadable 0"; return 0; }; if [ "$n" -gt 1048576 ]; then echo "$3 large 0"; return 0; fi; echo "$3 $k $n"; head -c "$n" -- "$f"; }; show "$1" "$2" file; show "$1" "$2.mimir-backup" backup"#;
/// Writes the file `$1/$2` below the home from what it reads: first the
/// file as it was read (`$3` bytes, or `none` for no file), then the new
/// one (`$4` bytes, or `delete` for none). Only if the file is still
/// exactly what was read (48 otherwise), no link (46), a regular file of
/// the user (47, 49). The directory must be the user's (49) and writable
/// for nobody else (50), as whoever writes there can exchange every file
/// in it; the write bit of the group counts as nobody else only where the
/// group is the user's own private one (the umask 002 of many systems).
///
/// The new file is written in a directory beside it that `mktemp` makes,
/// with a name nobody can know before and for the user alone; nothing that
/// is there is written over (`set -C`). It keeps the mode of the old one or
/// is the user's alone. Right before the renames the file is compared once
/// more: what was written into it meanwhile is not lost (48). Then the old
/// file becomes the backup `$2.mimir-backup` beside it (a link there is
/// replaced, not followed), unless `$5` is `keep` and there is a backup:
/// the old file has entries of Mimir's then, and the backup is the file
/// from before them. The new one is renamed into place. Without
/// `cmp` or `mktemp` nothing is written (45).
const WRITE_SETTINGS: &str = r#"PATH=/usr/local/bin:/usr/bin:/bin:$PATH; export PATH; cd -- "$HOME" || exit 125; umask 077; set -C; for c in cmp mktemp; do command -v "$c" >/dev/null 2>&1 || exit 45; done; d=./$1; f=$d/$2; b=$f.mimir-backup; if [ -L "$d" ]; then exit 46; fi; if [ -e "$d" ]; then [ -d "$d" ] || exit 47; else mkdir -- "$d" || exit 1; fi; [ -O "$d" ] || exit 49; l=$(LC_ALL=C ls -ldn -- "$d") || exit 1; case $l in d???????w*) exit 50;; d????w*) [ "$(id -un)" = "$(id -gn)" ] || exit 50; [ "$(id -g)" = "$(printf "%s\n" "$l" | tr -s " " | cut -d " " -f 4)" ] || exit 50;; d*) ;; *) exit 47;; esac; if [ -L "$f" ]; then exit 46; fi; case $3 in none) if [ -e "$f" ]; then exit 48; fi;; *) [ -f "$f" ] || exit 48; [ -O "$f" ] || exit 49;; esac; if [ -L "$b" ]; then rm -f -- "$b" || exit 1; elif [ -e "$b" ]; then [ -f "$b" ] || exit 47; fi; t=$(mktemp -d "$d/.$2.mimir-XXXXXXXXXX") || exit 1; [ -d "$t" ] || exit 1; trap "rm -f -- \"\$t/old\" \"\$t/new\"; rmdir -- \"\$t\"" EXIT; trap "exit 1" HUP INT TERM; case $3 in none) ;; *) head -c "$3" > "$t/old" || exit 1; [ "$(wc -c < "$t/old" | tr -d " ")" = "$3" ] || exit 1; cmp -s -- "$t/old" "$f" || exit 48;; esac; case $4 in delete) ;; *) case $3 in none) ;; *) cp -p -- "$f" "$t/new" || exit 1;; esac; head -c "$4" >| "$t/new" || exit 1; [ "$(wc -c < "$t/new" | tr -d " ")" = "$4" ] || exit 1;; esac; if [ -L "$d" ] || [ -L "$f" ]; then exit 46; fi; case $3 in none) if [ -e "$f" ]; then exit 48; fi;; *) cmp -s -- "$t/old" "$f" || exit 48; if [ "$5" = keep ] && [ -f "$b" ]; then :; else mv -f -- "$t/old" "$b" || exit 1; fi;; esac; case $4 in delete) rm -f -- "$f" || exit 1;; *) mv -f -- "$t/new" "$f" || exit 1;; esac; exit 0"#;
/// The mark in the environment of the session `$1` on Mimir's tmux server
/// on the host, as tmux prints it (`MIMIR_PANE_MARK=<mark>`).
const SESSION_MARK: &str = r#"unset TMUX TMUX_PANE; exec tmux -L @SERVER@ -f /dev/null show-environment -t "=$1" MIMIR_PANE_MARK 2>/dev/null"#;
/// The exit codes of the scripts about the hooks for what is not as it
/// must be on the host.
const UNSAFE_PLACE: [i32; 5] = [46, 47, 49, 50, 51];
/// The exit code of [`WRITE_SETTINGS`] for a file that changed since it
/// was read.
const CHANGED: i32 = 48;

/// What the system of the host says of the processes whose environment
/// holds exactly the mark `$1`, in the form `crate::pane_mark::marked_root_in`
/// reads: the `Uid:` line of this script's own process (the login user),
/// then for each such process its `Uid:` line and its `stat` line. Only
/// the processes whose environment the login user may read are found. The
/// mark is a word of its own and is never put into this script's own
/// environment. Without `grep -z` nothing is found, and nothing is told.
const FIND_MARKED: &str = r#"me=$(grep '^Uid:' "/proc/$$/status" 2>/dev/null) || exit 0; printf '%s\n' "$me"; for file in $(grep -l -z -x -F -e "MIMIR_PANE_MARK=$1" /proc/[0-9]*/environ 2>/dev/null); do dir=${file%/environ}; owner=$(grep '^Uid:' "$dir/status" 2>/dev/null) || continue; stat=$(cat -- "$dir/stat" 2>/dev/null) || continue; printf '%s\n%s\n' "$owner" "$stat"; done; exit 0"#;

/// The exit code of a script of Mimir's that did not find on the host what
/// it was asked for.
const NOT_THERE: i32 = 44;
/// The exit code of a script of Mimir's on a host that lacks a program the
/// script needs.
const LACKING: i32 = 45;
/// The exit codes of a shell that could not start a program, or did not
/// find it.
const NOT_STARTED: [i32; 2] = [126, 127];
/// The number of the first process in the session `$1` on Mimir's own tmux
/// server on the host: the process of its first pane. `=` and `:` mean
/// this session and no other whose name starts like it. Without tmux the
/// script says that the host lacks it (45); tmux itself says no when the
/// session or its server is not there. No server is started.
const FIRST_PROCESS: &str = r##"unset TMUX TMUX_PANE; command -v tmux >/dev/null 2>&1 || exit 45; exec tmux -L @SERVER@ -f /dev/null list-panes -s -t "=$1:" -F "#{pane_pid}" 2>/dev/null"##;
/// The processes of the host: number, parent and command line of each,
/// with the same columns and signs whatever language the host speaks.
const PROCESSES: &str = r#"LC_ALL=C; export LC_ALL; exec ps -eo pid=,ppid=,args="#;
/// What the system of the host says of the process `$1`, in the form
/// `crate::host::shell_waits_in` reads: its `stat` line; `front`, then the
/// `stat` line of every process whose group is the foreground group of its
/// terminal, whoever its parent is (`front?` if that group is not known);
/// then `termios` with the words of `stty -a` for that terminal, a pseudo
/// terminal found by the device number in the `stat` line (`termios?` if
/// it cannot be read). Nothing if the process is gone. The fields of a
/// `stat` line are read after its last `) `, so that a name cannot stand
/// in for them; a name with a line break in it leaves a line that is no
/// process, which reads as no. `stty` is the one on the host's `PATH`, else
/// `/bin/stty`; globbing is off wherever words are split.
const SHELL_WAITS: &str = r#"p=$1; stat=$(cat -- "/proc/$p/stat" 2>/dev/null) || exit 0; [ -n "$stat" ] || exit 0; printf '%s\n' "$stat"; set -f; set -- ${stat##*') '}; tty=$5 front=$6; [ "$tty" -ge 0 ] 2>/dev/null || tty=; [ "$front" -ge 0 ] 2>/dev/null || { printf 'front?\ntermios?\n'; exit 0; }; echo front; set +f; cat /proc/[0-9]*/stat 2>/dev/null | { set -f; while IFS= read -r line || [ -n "$line" ]; do set -- ${line##*') '}; [ "$3" = "$front" ] && printf '%s\n' "$line"; done; }; set -f; modes=; if [ -n "$tty" ] && [ $(( (tty >> 8) & 4095 )) -eq 136 ]; then pts=/dev/pts/$(( (tty & 255) | ((tty >> 12) & 1048320) )); stty=$(command -v stty) || stty=/bin/stty; [ -c "$pts" ] && modes=$(LC_ALL=C "$stty" -a <"$pts" 2>/dev/null) || modes=; fi; if [ -n "$modes" ]; then printf 'termios'; printf ' %s' $modes; printf '\n'; else echo 'termios?'; fi"#;
/// Where the process `$1` works, as the system of the host says it.
const WORKING_DIRECTORY: &str = r#"exec readlink -- "/proc/$1/cwd""#;
/// What every script begins with that asks Git on a host: without Git it
/// says that the host lacks it (45), and `g` is Git with everything off
/// that the configuration of a repository could start, as on this machine
/// (`crate::host::git_in` says what and why). No option a very old Git
/// would refuse: those are variables, which it does not read.
macro_rules! git_on_host {
    () => {
        "command -v git >/dev/null 2>&1 || exit 45; GIT_TERMINAL_PROMPT=0; GIT_OPTIONAL_LOCKS=0; GIT_NO_LAZY_FETCH=1; GIT_ALLOW_PROTOCOL=none; LC_ALL=C; export GIT_TERMINAL_PROMPT GIT_OPTIONAL_LOCKS GIT_NO_LAZY_FETCH GIT_ALLOW_PROTOCOL LC_ALL; unset GIT_DIR GIT_WORK_TREE GIT_COMMON_DIR GIT_INDEX_FILE; g() { git --no-pager -c core.fsmonitor=false -c core.hooksPath=/dev/null \"$@\"; }; "
    };
}
/// The remote `origin` of the repository in the directory `$1`, which is an
/// absolute path that was checked to be plain text: Git is given it as the
/// value of `-C`, never as part of a script. Without Git the script says
/// that the host lacks it (45); Git itself says no (2, 128) for a
/// directory without that remote or outside a repository. It never asks a
/// question.
const REMOTE_ORIGIN: &str = concat!(
    git_on_host!(),
    r##"g -C "$1" remote get-url origin 2>/dev/null"##
);
/// Where in Git the directory `$1` is, in the lines `crate::git_head::head_in`
/// reads: `main` or `worktree <name>`, then `branch <name>` or
/// `detached <commit>`. The directory is an absolute path that was checked
/// to be plain text, given to Git as the value of `-C` and never part of a
/// script. A linked worktree is told by the file `commondir` in the data
/// Git keeps for it; its name is the name of that place. Nothing is
/// printed for a directory outside a repository or without a commit to
/// stand on, and both lines only once both are known. Without Git the
/// script says that the host lacks it (45). It never asks a question.
const GIT_HEAD: &str = concat!(
    git_on_host!(),
    r##"data=$(g -C "$1" rev-parse --absolute-git-dir 2>/dev/null) || exit 0; if head=$(g -C "$1" symbolic-ref -q --short HEAD 2>/dev/null); then at="branch $head"; elif head=$(g -C "$1" rev-parse -q --verify --short HEAD 2>/dev/null); then at="detached $head"; else exit 0; fi; if [ -f "$data/commondir" ]; then printf 'worktree %s\n' "${data##*/}"; else echo main; fi; printf '%s\n' "$at""##
);
/// The top of the worktree the directory `$1` is in, as `git rev-parse
/// --show-toplevel` prints it: one line with an absolute path, read by
/// `crate::git_head::top_in`. The directory is an absolute path that was
/// checked to be plain text, given to Git as the value of `-C` and never
/// part of a script. Git says no (128) for a directory in no worktree.
/// Without Git the script says that the host lacks it (45). It never asks
/// a question.
const GIT_TOP: &str = concat!(
    git_on_host!(),
    r##"g -C "$1" rev-parse --show-toplevel 2>/dev/null"##
);
/// Lists the regular files of a directory below the home. The words are
/// the names of the path, one below the other. Each of them is looked at
/// before it is entered: a name that is a link, or no directory, leads
/// nowhere, and then nothing is printed. Every name stands behind `./`,
/// so that one that starts with a dash is no option to anybody.
///
/// A line for each file: its time of change in seconds, its size, and its
/// name between `./` and `/`. A name cannot have a slash in it, so a name
/// with a line break in it makes no line that ends like a whole one. Links
/// are not followed and not listed (`-type f`). A file that goes away
/// while it is listed is left out; a host without `stat -c` or `find`
/// says that it lacks them (45).
///
/// One line and no exclamation mark, like the other scripts: the login
/// shell of the host hands it on as one word, and not every shell takes a
/// line break or that mark inside a word as it stands.
const LIST_FILES: &str = r##"cd -- "$HOME" || exit 125; for name in "$@"; do [ -L "./$name" ] && exit 0; [ -d "./$name" ] && cd -- "./$name" || exit 0; done; stat -c '%Y %s %n/' -- . >/dev/null 2>&1 || exit 45; find . -maxdepth 1 -type f -exec stat -c '%Y %s %n/' -- {} + 2>/dev/null; [ "$?" -lt 126 ] || exit 45; exit 0"##;
/// Prints the last `$1` bytes of a regular file below the home. The words
/// after `$1` are the names of the path, looked at one by one as in
/// [`LIST_FILES`]; the last one has to be a regular file and no link. A
/// pipe is not opened. If the path leads to no such file the script says
/// so by its exit code (44).
const READ_END: &str = r##"most=$1; shift; cd -- "$HOME" || exit 125; while [ "$#" -gt 1 ]; do [ -L "./$1" ] && exit 44; [ -d "./$1" ] && cd -- "./$1" || exit 44; shift; done; [ "$#" -eq 1 ] || exit 44; [ -L "./$1" ] && exit 44; [ -f "./$1" ] || exit 44; exec tail -c "$most" -- "./$1""##;

/// The `ssh` program and its files.
///
/// In the program the user's own configuration, known hosts and agent
/// apply (`for_user`). Tests name every one, so that nothing of the user's
/// is read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshClient {
    pub program: PathBuf,
    /// The configuration file; the user's own if `None`.
    pub config: Option<PathBuf>,
    /// The file of known hosts; the user's own if `None`.
    pub known_hosts: Option<PathBuf>,
    /// Mimir's own file of known hosts (`docs/SPEC.md`, "Übernahme aus der
    /// Go-Version"): what the user took over from the old Mimir. `ssh`
    /// reads it beside the others as one of its global files, which it
    /// never writes; a key it learns goes where it always goes. `None`
    /// for none. It has to be a path [`SshClient::takes_path`] takes.
    pub own_known_hosts: Option<PathBuf>,
    /// Whether the SSH agent of the session may be asked for keys.
    pub agent: bool,
    /// Where the sockets of the shared connections are. It has to be an
    /// absolute path of a directory only the user can enter.
    pub control_directory: PathBuf,
}

/// The variables through which a program finds the user's SSH agent.
pub const AGENT_VARIABLES: [&str; 2] = ["SSH_AUTH_SOCK", "SSH_AGENT_PID"];

/// An `ssh` of this program, started the one way every `ssh` of Mimir is
/// started: for a client that may not ask an agent, without the variables
/// that name the user's agent ([`AGENT_VARIABLES`]). `IdentityAgent=none`
/// keeps that `ssh` itself away from the agent, but not what it starts: a
/// `ProxyCommand` or `KnownHostsCommand` of the configuration runs with
/// its environment and would reach the user's agent through
/// `SSH_AUTH_SOCK` (`docs/SPEC.md`, "Kein Agent ohne Erlaubnis").
fn ssh_process(program: impl AsRef<std::ffi::OsStr>, agent: bool) -> tokio::process::Command {
    let mut ssh = tokio::process::Command::new(program);
    if !agent {
        for name in AGENT_VARIABLES {
            ssh.env_remove(name);
        }
    }
    ssh
}

impl SshClient {
    /// The `ssh` of this client as a process to start, with the
    /// environment this client allows it ([`ssh_process`]).
    fn process(&self) -> tokio::process::Command {
        ssh_process(&self.program, self.agent)
    }

    /// The same, for a thread that may block.
    fn blocking_process(&self) -> std::process::Command {
        let mut ssh = std::process::Command::new(&self.program);
        if !self.agent {
            for name in AGENT_VARIABLES {
                ssh.env_remove(name);
            }
        }
        ssh
    }

    /// The same, as what a terminal starts: `start` is the `ssh` of this
    /// client or a shell that becomes it.
    fn terminal_process(&self, start: PtyCommand) -> PtyCommand {
        if self.agent {
            return start;
        }
        AGENT_VARIABLES
            .into_iter()
            .fold(start, |command, name| command.env_remove(name))
    }

    /// The variables an `ssh` of this client must not get from Mimir's
    /// environment.
    fn withheld(&self) -> &'static [&'static str] {
        if self.agent {
            &[]
        } else {
            &AGENT_VARIABLES
        }
    }

    /// The system's `ssh` with the user's own files.
    pub fn for_user(control_directory: PathBuf) -> Self {
        Self {
            program: PathBuf::from("ssh"),
            config: None,
            known_hosts: None,
            own_known_hosts: None,
            agent: true,
            control_directory,
        }
    }

    /// Whether `ssh` reads this path as it is meant when it is given as an
    /// option: text without a blank, a quote, a backslash or a percent
    /// sign.
    pub fn takes_path(path: &Path) -> bool {
        option_path(path).is_ok()
    }

    /// What `ssh -G` prints for this host and port with the files of known
    /// hosts this client names: what the import of the Go version's known
    /// hosts compares with (`crate::known_hosts::import_file_checked`). It
    /// reads the configuration and connects to nothing. Blocking, for a
    /// thread away from the runtime; `None` if `ssh` fails, prints what is
    /// not text, or takes longer than a question about a connection may.
    pub(crate) fn known_hosts_dump(&self, host: &str, port: u16) -> Option<String> {
        check_word("host", host, 253, host_byte).ok()?;
        let mut ssh = self.blocking_process();
        if let Some(config) = &self.config {
            ssh.arg("-F").arg(config);
        }
        if let Some(known_hosts) = &self.known_hosts {
            let path = option_path(known_hosts).ok()?;
            ssh.arg("-o").arg(format!("UserKnownHostsFile={path}"));
        }
        if let Some(global) = self.global_known_hosts().ok()? {
            ssh.arg("-o").arg(format!("GlobalKnownHostsFile={global}"));
        }
        ssh.arg("-p")
            .arg(port.to_string())
            .args(["-G", "--", host])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = spawn::start_blocking(&mut ssh).ok()?;
        let until = Instant::now() + CHECK_PATIENCE;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        };
        let mut printed = String::new();
        let stdout = child.stdout.take()?;
        std::io::Read::read_to_string(
            &mut std::io::Read::take(stdout, MAX_OUTPUT as u64),
            &mut printed,
        )
        .ok()?;
        status.success().then_some(printed)
    }
}

/// The files of known hosts of the system, as `ssh` reads them when
/// nothing else is said (`GlobalKnownHostsFile`). Mimir's own file is read
/// after them; naming the option replaces what it would be otherwise.
const SYSTEM_KNOWN_HOSTS: &str = "/etc/ssh/ssh_known_hosts /etc/ssh/ssh_known_hosts2";

impl SshClient {
    /// The value of `GlobalKnownHostsFile` for this client, if it sets one:
    /// with a file of known hosts of its own (tests) no file of the system
    /// is read, and Mimir's own file is read after the system's.
    fn global_known_hosts(&self) -> Result<Option<String>, HostError> {
        let own = self
            .own_known_hosts
            .as_deref()
            .map(option_path)
            .transpose()?;
        Ok(match (&self.known_hosts, own) {
            (Some(_), Some(own)) => Some(own),
            (Some(_), None) => Some("/dev/null".to_owned()),
            (None, Some(own)) => Some(format!("{SYSTEM_KNOWN_HOSTS} {own}")),
            (None, None) => None,
        })
    }
}

/// How much a command on the host may give back.
#[derive(Debug, Clone, Copy)]
enum Most {
    /// Up to this many bytes. An answer that is longer is refused: it
    /// would not be whole.
    Whole(usize),
    /// The first so many bytes. What the host sends after them is not
    /// read, and its command is cut off.
    Start(usize),
}

impl Most {
    fn bytes(self) -> usize {
        match self {
            Self::Whole(bytes) | Self::Start(bytes) => bytes,
        }
    }
}

/// The sessions that stay on the shared connections of one host.
struct Carriers {
    /// How many each connection carries, the first connection first.
    taken: Vec<usize>,
    /// How many one connection may carry: fewer than Mimir starts with
    /// once the server has refused one.
    limit: usize,
}

/// A place on a shared connection, taken for a session that stays. It is
/// free again when this is dropped.
pub struct Place {
    carrier: usize,
    carriers: Arc<std::sync::Mutex<Carriers>>,
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Ok(mut carriers) = self.carriers.lock() {
            if let Some(taken) = carriers.taken.get_mut(self.carrier) {
                *taken = taken.saturating_sub(1);
            }
        }
    }
}

/// The count of the places cannot be read: something panicked while it
/// held it.
fn broken() -> HostError {
    HostError::Spawn("the places on the connections of the host are not known".into())
}

/// A machine reached over SSH.
pub struct SshHost {
    profile: SshProfile,
    client: SshClient,
    /// What the shared connections of this host are found by in this run
    /// ([`own_connection`]): the directory of the sockets and the digest of
    /// the way of the profile. It has the form of the path of a socket and
    /// is none: every login gets a new one ([`SshHost::new_socket`]).
    connections: String,
    /// How many sessions that stay each shared connection carries, and
    /// how many one may carry.
    carriers: Arc<std::sync::Mutex<Carriers>>,
    /// The program that carries the connection through the jump host of
    /// the profile, as `ssh` wants it for `ProxyCommand`.
    jump: Option<String>,
    /// The same as words, without what it is to do: for `ssh -G`.
    jump_words: Option<Vec<String>>,
    /// Held while a connection is being made, so that two panes do not
    /// make two.
    connecting: Arc<Mutex<()>>,
    /// Held by the one pane that is on its way to this host: places are
    /// counted and connections are asked for room by one at a time.
    turn: Arc<Mutex<()>>,
    /// The switch of the profile: report the hooks of this host. Changed
    /// by the user while the host is in use.
    hooks_on: AtomicBool,
    /// The switch of the profile: the hooks of this host also check.
    check_on: AtomicBool,
    /// What the agents of this host are, as the profile says: autonomous
    /// (`true`) or personal. It goes into the checking entry the next plan
    /// writes ("Wenn Mimir fehlt").
    agents_autonomous: AtomicBool,
    /// What the checking hook of this host does, and the id of its bar list
    /// if it is not the one of Mimir, as the profile says.
    mode: std::sync::Mutex<(mimir_proto::ssh::HookMode, Option<String>)>,
    /// The level of the record of the agents of this host, as the profile
    /// says (`RecordLevel` as its index in `RecordLevel::ALL`).
    record_on: AtomicU8,
    /// What a socket for the hooks of this host needs on this machine;
    /// without it no hook of the host reaches Mimir.
    serving: Option<HookServing>,
    /// Whether the user's SSH settings forward their agent to this host,
    /// and when that was asked ([`SshHost::forwards_agent`]).
    agent_forward: Mutex<Option<(Instant, bool)>>,
    /// Held while the forwarding of the hooks is set up or ended.
    hook_turn: Mutex<()>,
    /// The forwarding of the socket of the hooks.
    forwarding: std::sync::Mutex<Forwarding>,
    /// The gate of Mimir's tmux server on the host, shared by every client
    /// of it and every end of a session there, over whichever of the
    /// shared connections, and with a host made anew for the same machine.
    gate: Arc<ServerGate>,
    /// The port forwards over the shared connections, in the order they
    /// were made. Held across the question to `ssh`, so that forwards are
    /// made and ended one at a time.
    port_forwards: Mutex<Vec<OpenForward>>,
    /// The last login found something at the path of its socket that its
    /// `ssh` did not make ([`own_connection::watched`]).
    foreign: Arc<AtomicBool>,
    /// See [`SshHost::changed_key`].
    changed_key: std::sync::Mutex<Option<crate::connect_failure::ChangedKey>>,
    /// The last attempt at a login: what its `ssh` handed over, and who
    /// else could write on its terminal (`crate::handed_key`).
    attempt: std::sync::Mutex<Attempt>,
}

/// A port forward over one of the shared connections.
#[derive(Debug, Clone)]
struct OpenForward {
    forward: PortForward,
    /// The connection it was made on.
    carrier: usize,
    /// The process of the master of that connection: a new connection at
    /// the same place has another one, and forwards nothing.
    master: u32,
}

/// The argument of `ssh -L` for a forward: always on [`FORWARD_BIND`]. The
/// forward has passed [`forward_problem`], so nothing in it can be read as
/// anything but a port or a host.
fn local_spec(forward: &PortForward) -> String {
    format!(
        "{FORWARD_BIND}:{}:{}:{}",
        forward.local_port, forward.remote_host, forward.remote_port
    )
}

/// The forwarding of the socket of the hooks of a host.
#[derive(Default)]
struct Forwarding {
    /// The shared connection it was tried on; `None` before, and after it
    /// was ended.
    carrier: Option<usize>,
    /// The process of the master of that connection: a new connection at
    /// the same place has another one, and forwards nothing yet.
    master: Option<u32>,
    /// How it went on that connection.
    state: Option<Result<Forwarded, HostHooksProblem>>,
    /// The sender of the host, once asked.
    sender: Option<HookSender>,
    /// The checker of the host, once asked.
    checker: Option<HookSender>,
    /// The host's `timeout` fails as the shell around the checker runs it
    /// ([`HOOK_DEADLINE`]), as asked on the last forward.
    deadline_refused: bool,
    /// When the host was last asked whether the forwarded socket is still
    /// there; `None` since it was forwarded.
    checked: Option<Instant>,
}

/// How often at most a host is asked whether the forwarded socket of its
/// hooks is still there. The window asks how the hooks stand with every
/// round of the agents; one command over the side channel every half
/// minute is cheap, and a socket that went is noticed soon enough for a
/// state that the session files stand in for meanwhile.
pub const SOCKET_CHECK_INTERVAL: Duration = Duration::from_secs(30);

/// Whether the socket of the hooks on a host is due to be checked now,
/// when it was checked last at `checked`: at the first question after it
/// was forwarded, then once the interval is over. A time later than now
/// makes nothing due.
fn socket_check_due(checked: Option<Instant>, now: Instant) -> bool {
    checked.is_none_or(|at| {
        now.checked_duration_since(at)
            .is_some_and(|since| since >= SOCKET_CHECK_INTERVAL)
    })
}

/// The process of a master as `ssh -O check` names it on its standard
/// error: `Master running (pid=<number>)`. What `ssh` says is read only for
/// that number.
pub(crate) fn master_process(said: &[u8]) -> Option<u32> {
    let text = std::str::from_utf8(said).ok()?;
    let start = text.find("(pid=")? + "(pid=".len();
    let rest = &text[start..];
    let end = rest.find(')')?;
    let number = &rest[..end];
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    number.parse::<u32>().ok().filter(|pid| *pid > 0)
}

/// How the forwarding went, as the window is told.
fn forward_of(forwarding: &Forwarding) -> HostHooksForward {
    match &forwarding.state {
        None => HostHooksForward::Off,
        Some(Ok(_)) => HostHooksForward::Up,
        Some(Err(problem)) => HostHooksForward::Failed { problem: *problem },
    }
}

/// A socket of the host forwarded to one of this machine.
struct Forwarded {
    /// The path on the host.
    remote: String,
    /// Which socket stands there, as the host said right after it was
    /// forwarded ([`CHECK_HOOK_SOCKET`]); empty if it did not say.
    which: Vec<u8>,
    /// The socket here, served as long as this is kept.
    server: RemoteHookServer,
}

impl SshHost {
    /// A host from a profile. Everything that reaches the command line of
    /// `ssh` is checked here once more, whoever checked it before: a value
    /// that `ssh` could read as an option or take apart is refused.
    pub fn new(profile: SshProfile, client: SshClient) -> Result<Self, HostError> {
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';
        if profile.id.is_empty() || profile.id.len() > 64 || !profile.id.bytes().all(plain) {
            return Err(invalid("the profile has no usable id"));
        }
        check_word("host", &profile.host, 253, host_byte)?;
        check_word("user", &profile.user, 128, user_byte)?;
        if profile.port == 0 {
            return Err(invalid("the port is zero"));
        }
        if profile.auth == SshAuth::Key {
            let path = &profile.key_path;
            if path.is_empty()
                || path.len() > 1024
                || path.starts_with('-')
                || path.chars().any(char::is_control)
            {
                return Err(invalid("the path of the key is empty or not a path"));
            }
        }
        if !client.control_directory.is_absolute() {
            return Err(invalid("the directory of the connections is not absolute"));
        }
        let files = [
            Some(&client.control_directory),
            client.known_hosts.as_ref(),
            client.own_known_hosts.as_ref(),
            client.config.as_ref(),
        ];
        for file in files.into_iter().flatten() {
            option_path(file)?;
        }
        let (jump, jump_words) = match &profile.jump {
            Some(jump) => (
                Some(jump_command(&profile, jump, &client)?),
                Some(jump_words(&profile, jump, &client)?),
            ),
            None => (None, None),
        };
        // The name says which profile it belongs to and how that profile
        // connects: a profile that was changed does not find the connection
        // that was made before the change, and one that was changed back
        // does.
        let Some(run) = run_part() else {
            return Err(invalid(NO_RANDOM));
        };
        let how = way_digest(
            run,
            // As `Debug` writes it: every text quoted, so that no two ways
            // read alike.
            &format!(
                "{:?}",
                (
                    &profile.id,
                    &profile.host,
                    profile.port,
                    &profile.user,
                    &profile.auth,
                    &profile.key_path,
                    // The way there belongs to how: another jump host,
                    // another connection. So does a key of Mimir's.
                    &jump,
                    &profile.login,
                )
            ),
        );
        // Short, because `ssh` takes only a short path: the start of the id
        // for whoever looks into the directory, then the number that
        // tells the connections of one host apart, the rest is in the
        // hash. The name is as long for every connection.
        let start: String = profile.id.chars().take(14).collect();
        let name = format!("{start}{}", numbered(&how, 0));
        let connections = option_path(&client.control_directory.join(name))?;
        if connections.len() > MAX_SOCKET_PATH {
            return Err(invalid(format!(
                "the path for the socket of the connection is too long for ssh \
                 ({} bytes, at most {MAX_SOCKET_PATH})",
                connections.len()
            )));
        }
        let hooks_on = AtomicBool::new(profile.hooks);
        let check_on = AtomicBool::new(profile.hooks_check);
        let agents_autonomous =
            AtomicBool::new(profile.agents == mimir_proto::ssh::HostAgents::Autonomous);
        let mode = std::sync::Mutex::new((profile.hooks_mode, profile.bar_set.clone()));
        let record_on = AtomicU8::new(level_index(profile.records()));
        let gate = ServerGate::on_host(&profile.user, &profile.host, profile.port);
        Ok(Self {
            profile,
            client,
            connections,
            carriers: Arc::new(std::sync::Mutex::new(Carriers {
                taken: Vec::new(),
                limit: PANES_PER_CONNECTION,
            })),
            jump,
            jump_words,
            connecting: Arc::new(Mutex::new(())),
            turn: Arc::new(Mutex::new(())),
            hooks_on,
            check_on,
            agents_autonomous,
            mode,
            record_on,
            serving: None,
            agent_forward: Mutex::new(None),
            hook_turn: Mutex::new(()),
            forwarding: std::sync::Mutex::new(Forwarding::default()),
            gate,
            port_forwards: Mutex::new(Vec::new()),
            foreign: Arc::new(AtomicBool::new(false)),
            changed_key: std::sync::Mutex::new(None),
            attempt: std::sync::Mutex::new(Attempt {
                way: Way::of(None),
                watch: None,
            }),
        })
    }

    /// The host with what a socket for its hooks needs on this machine.
    pub(crate) fn with_hooks(mut self, serving: Option<HookServing>) -> Self {
        self.serving = serving;
        self
    }

    /// Switches the reporting of the hooks of this host, as the profile now
    /// says. Off takes effect for what is set up from now on; whoever
    /// switches it off ends what runs ([`Host::stop_hooks`]).
    pub(crate) fn switch_hooks(&self, on: bool) {
        self.hooks_on.store(on, Ordering::SeqCst);
    }

    /// Whether the profile asks for the hooks of this host.
    pub(crate) fn hooks_wanted(&self) -> bool {
        self.hooks_on.load(Ordering::SeqCst)
    }

    /// Switches whether the hooks of this host also check, as the profile
    /// now says: what the next plan writes, and what the window is told.
    pub(crate) fn switch_check(&self, on: bool) {
        self.check_on.store(on, Ordering::SeqCst);
    }

    /// Whether the profile asks for the hooks of this host to check too.
    pub(crate) fn check_wanted(&self) -> bool {
        self.check_on.load(Ordering::SeqCst)
    }

    /// Sets what the agents of this host are, as the profile now says.
    pub(crate) fn switch_agents(&self, agents: mimir_proto::ssh::HostAgents) {
        self.agents_autonomous.store(
            agents == mimir_proto::ssh::HostAgents::Autonomous,
            Ordering::SeqCst,
        );
    }

    /// What the agents of this host are, as the profile says.
    pub(crate) fn agents(&self) -> mimir_proto::ssh::HostAgents {
        if self.agents_autonomous.load(Ordering::SeqCst) {
            mimir_proto::ssh::HostAgents::Autonomous
        } else {
            mimir_proto::ssh::HostAgents::Personal
        }
    }

    /// Sets what the checking hook of this host does and by which bar list,
    /// as the profile now says: what the next plan writes.
    pub(crate) fn switch_mode(&self, mode: mimir_proto::ssh::HookMode, bar_set: Option<String>) {
        *self.mode.lock().unwrap_or_else(PoisonError::into_inner) = (mode, bar_set);
    }

    /// What the checking hook of this host does, as the profile says.
    pub(crate) fn hook_mode(&self) -> mimir_proto::ssh::HookMode {
        self.mode.lock().unwrap_or_else(PoisonError::into_inner).0
    }

    /// The bar list for the hook entry on the host, where the hook decides
    /// nothing else; read now, away from the runtime. Without a store the one
    /// that comes with Mimir.
    pub(crate) async fn bar_list(&self) -> Option<Vec<Vec<String>>> {
        let (mode, set) = self
            .mode
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if mode != mimir_proto::ssh::HookMode::OnlyBar {
            return None;
        }
        let Some(store) = self.serving.as_ref().and_then(|serving| serving.store.clone()) else {
            return Some(mimir_judge::bar::destructive());
        };
        let read = tokio::task::spawn_blocking(move || {
            crate::bar_sets::read_bar(&store, &crate::seal::for_process(), set.as_deref())
        });
        Some(
            read.await
                .unwrap_or_else(|_| mimir_judge::bar::destructive()),
        )
    }

    /// Sets the level of the record of the agents of this host, as the
    /// profile now says: what the next plan writes and what the core keeps
    /// of what comes ("Aufzeichnung der Agenten").
    pub(crate) fn switch_record(&self, level: RecordLevel) {
        self.record_on.store(level_index(level), Ordering::SeqCst);
    }

    /// The level of the record the profile asks for.
    pub(crate) fn record_wanted(&self) -> RecordLevel {
        let index = usize::from(self.record_on.load(Ordering::SeqCst));
        // Nothing else is ever stored; if it were, nothing is recorded.
        RecordLevel::ALL
            .get(index)
            .copied()
            .unwrap_or(RecordLevel::Off)
    }

    /// Takes over what an older host of the same profile forwarded for the
    /// hooks: the socket on the host is the same, and only one host may set
    /// it up or take it away. The older one is left with nothing of it.
    pub(crate) fn take_hooks_from(&self, older: &SshHost) {
        let taken = std::mem::take(&mut *older.forwarding());
        *self.forwarding() = taken;
    }

    fn forwarding(&self) -> std::sync::MutexGuard<'_, Forwarding> {
        self.forwarding
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The path of the socket of the hooks on the host while it is
    /// forwarded and the profile asks for it: what a new pane gets in
    /// `MIMIR_HOOK_SOCKET`.
    fn hook_socket_now(&self) -> Option<String> {
        if !self.hooks_wanted() {
            return None;
        }
        match &self.forwarding().state {
            Some(Ok(forwarded)) => Some(forwarded.remote.clone()),
            _ => None,
        }
    }

    /// The mark in the environment of a session on the host, if it has one
    /// of the one form: a session that an earlier pane or an earlier run
    /// made keeps the mark it was given, and its hooks name that one.
    pub(crate) async fn session_mark(&self, session: &str) -> Option<PaneMark> {
        check_session(session).ok()?;
        let most = Most::Whole(64);
        let told = self
            .side_within(SESSION_MARK, &[session], None, most)
            .await
            .ok()?;
        let text = std::str::from_utf8(&told).ok()?;
        let line = text.strip_suffix('\n').unwrap_or(text);
        PaneMark::parse(line.strip_prefix("MIMIR_PANE_MARK=")?)
    }

    /// `ssh` for a request to the master of one of the shared connections
    /// that forwards or ends a forward (`-O forward|cancel`). It reads no
    /// configuration, neither the user's nor the one a test names: `ssh`
    /// sends every `LocalForward`, `RemoteForward` and `DynamicForward` the
    /// configuration names for the host along with the one asked for, and
    /// a cancel would end the user's own forwards. The socket is named on
    /// the command line; nothing else of a configuration matters to such a
    /// request (`docs/BLOCKED.md`, "Port-Weiterleitung", item 14).
    fn forward_request(&self, carrier: usize) -> tokio::process::Command {
        self.to_master(carrier, Some(Path::new("/dev/null")))
    }

    /// `ssh` for a request to the master of one of the shared connections
    /// (`-O`), with this configuration. The one place such a request is
    /// begun. It never logs in by itself: where a master does not answer as
    /// one, `ssh` drops the request and goes on to the host (seen with
    /// OpenSSH 9.2), so [`RIDING`] stands here too.
    fn to_master(&self, carrier: usize, config: Option<&Path>) -> tokio::process::Command {
        let mut ssh = self.client.process();
        ssh.args(RIDING);
        if let Some(config) = config {
            ssh.arg("-F").arg(config);
        }
        ssh.arg("-o")
            .arg(format!("ControlPath={}", self.way_over(carrier)));
        ssh
    }

    /// Asks one of the shared connections to forward a socket of the host
    /// to one of this machine, or to end that (`ssh -O forward|cancel -R`).
    async fn forward_control(
        &self,
        carrier: usize,
        what: &str,
        remote: &str,
        local: &Path,
    ) -> bool {
        let Some(local) = local.to_str() else {
            return false;
        };
        if !usable_in_forward(remote) || !usable_in_forward(local) {
            return false;
        }
        let mut ssh = self.forward_request(carrier);
        ssh.args(["-O", what, "-R"])
            .arg(format!("{remote}:{local}"))
            .arg("--")
            .arg(&self.profile.host)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        matches!(
            timeout(CHECK_PATIENCE, spawn::status(&mut ssh)).await,
            Ok(Ok(status)) if status.success()
        )
    }

    /// Forwards the socket of the hooks over the connection that stands
    /// (see [`Host::start_hooks`]).
    async fn start_hooks_now(&self) -> HostHooksForward {
        let _turn = self.hook_turn.lock().await;
        // Off: nothing is made on the host and nothing is forwarded.
        if !self.hooks_wanted() {
            return HostHooksForward::Off;
        }
        let recorded = {
            let forwarding = self.forwarding();
            forwarding.carrier.zip(forwarding.master)
        };
        if let Some((carrier, master)) = recorded {
            if self.master(carrier).await == Some(master) {
                // The same connection: as it went, and a failure is not
                // tried again on it.
                return forward_of(&self.forwarding());
            }
            // The connection is gone, and what was forwarded over it. Its
            // socket here goes now; the one on the host on the next try.
            let gone = {
                let mut forwarding = self.forwarding();
                forwarding.carrier = None;
                forwarding.master = None;
                forwarding.checked = None;
                forwarding.state.take()
            };
            drop(gone);
        }
        let mut standing = None;
        for carrier in 0..self.carriers() {
            if let Some(master) = self.master(carrier).await {
                standing = Some((carrier, master));
                break;
            }
        }
        // Without a connection nothing is tried, and nothing is noted: the
        // next connect tries.
        let Some((carrier, master)) = standing else {
            return HostHooksForward::Failed {
                problem: HostHooksProblem::NotConnected,
            };
        };
        let outcome = self.forward_over(carrier).await;
        let mut forwarding = self.forwarding();
        forwarding.carrier = Some(carrier);
        forwarding.master = Some(master);
        forwarding.state = Some(outcome);
        forwarding.checked = None;
        forward_of(&forwarding)
    }

    /// Asks the host whether the forwarded socket of the hooks is still
    /// there, and still the same one: at the first question after it was forwarded, then at most
    /// once every [`SOCKET_CHECK_INTERVAL`]. One that went (taken away by
    /// someone, or by a cleaning of the host) is noted as
    /// [`HostHooksProblem::SocketGone`] and its forward ends; nothing is
    /// tried again on this connection, the next connect sets it up anew.
    /// Another socket in its place is somebody else's, who gets what the
    /// hooks send and answers their checks: noted as
    /// [`HostHooksProblem::SocketReplaced`], and taken away, so that a
    /// checked call asks the user again.
    /// While the forward is set up or ended, or the connection is not the
    /// one it was made on, nothing is asked.
    pub(crate) async fn check_hooks_socket(&self) {
        let Ok(_turn) = self.hook_turn.try_lock() else {
            return;
        };
        let now = Instant::now();
        let asked = {
            let mut forwarding = self.forwarding();
            let (remote, which) = match &forwarding.state {
                Some(Ok(forwarded)) => (forwarded.remote.clone(), forwarded.which.clone()),
                _ => return,
            };
            if !socket_check_due(forwarding.checked, now) {
                return;
            }
            forwarding.checked = Some(now);
            forwarding
                .carrier
                .zip(forwarding.master)
                .map(|(carrier, master)| (carrier, master, remote, which))
        };
        let Some((carrier, master, remote, which)) = asked else {
            return;
        };
        if self.master(carrier).await != Some(master) {
            return;
        }
        // Only a clear "no socket there" or "another one" counts; a host
        // that did not answer leaves the state as it was.
        let words = [remote.as_str()];
        let problem = match self.side_on(carrier, CHECK_HOOK_SOCKET, &words, None).await {
            Err(HostError::Failed(NOT_THERE)) => HostHooksProblem::SocketGone,
            Ok(now) if !which.is_empty() && !now.is_empty() && now != which => {
                HostHooksProblem::SocketReplaced
            }
            _ => return,
        };
        let gone = {
            let mut forwarding = self.forwarding();
            if forwarding.master != Some(master) {
                return;
            }
            forwarding.state.replace(Err(problem))
        };
        if let Some(Ok(forwarded)) = gone {
            let (remote, local) = (&forwarded.remote, forwarded.server.path());
            let _ = self.forward_control(carrier, "cancel", remote, local).await;
            if problem == HostHooksProblem::SocketReplaced {
                let directory = remote_hooks::remote_directory();
                let name = remote.rsplit('/').next().unwrap_or_default();
                let words = [directory.as_str(), name, "socket", ""];
                let _ = self
                    .side_on(carrier, REMOVE_HOOK_SOCKET, &words, None)
                    .await;
            }
            // The socket here goes with it.
            drop(forwarded);
        }
    }

    /// The process of the master of one of the shared connections, as it
    /// says itself (`ssh -O check`: "Master running (pid=…)"); `None` if
    /// there is none.
    async fn master(&self, carrier: usize) -> Option<u32> {
        let mut ssh = self.to_master(carrier, self.client.config.as_deref());
        ssh.args(["-O", "check", "--"])
            .arg(&self.profile.host)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let output = timeout(CHECK_PATIENCE, spawn::output(&mut ssh))
            .await
            .ok()?
            .ok()?;
        if !output.status.success() {
            return None;
        }
        master_process(&output.stderr)
    }

    /// The steps of forwarding over one connection: the sender, the
    /// directory with no old socket in it, the socket here, the forward.
    async fn forward_over(&self, carrier: usize) -> Result<Forwarded, HostHooksProblem> {
        let Some(serving) = &self.serving else {
            return Err(HostHooksProblem::NoHookServer);
        };
        let sender = match self.side_on(carrier, HOOK_SENDER, &[], None).await {
            Ok(told) => parse_sender(&told),
            Err(_) => return Err(HostHooksProblem::HostFailed),
        };
        self.forwarding().sender = sender.clone();
        if sender.is_none() {
            return Err(HostHooksProblem::NoSender);
        }
        // The checker too, whether or not the profile checks now: the page
        // Hooks says what the host could do. A host that does not answer
        // has none; the reporting goes on without it.
        let checker = match self.side_on(carrier, HOOK_CHECKER, &[], None).await {
            Ok(told) => parse_sender(&told),
            Err(_) => None,
        };
        // Where there is a checker, whether the deadline of the shell
        // around it works there: if not, every checked call asks, and the
        // page Hooks says why.
        let refused = checker.is_some()
            && matches!(
                self.side_on(carrier, HOOK_DEADLINE, &[], None).await,
                Ok(told) if deadline_refused(&told)
            );
        {
            let mut forwarding = self.forwarding();
            forwarding.checker = checker;
            forwarding.deadline_refused = refused;
        }
        // A socket of this device's own: another Mimir with the same
        // profile has another one, and neither removes the other's.
        let name = socket_name(&self.profile.id, &serving.device);
        let directory = remote_hooks::remote_directory();
        let words = [directory.as_str(), name.as_str()];
        let prepared = self
            .side_on(carrier, PREPARE_HOOK_SOCKET, &words, None)
            .await;
        let home = match prepared {
            Ok(told) => told
                .strip_suffix(b"\n")
                .and_then(directory_text)
                .ok_or(HostHooksProblem::HostFailed)?,
            Err(HostError::Failed(code)) if UNSAFE_PLACE.contains(&code) => {
                return Err(HostHooksProblem::DirectoryUnsafe)
            }
            Err(_) => return Err(HostHooksProblem::HostFailed),
        };
        let remote = remote_hooks::join(&home, &[&directory, &name]);
        if remote.len() > MAX_HOOK_SOCKET_PATH || !usable_in_forward(&remote) {
            return Err(HostHooksProblem::PathUnusable);
        }
        let server = RemoteHookServer::bind(serving, &self.profile.id)?;
        if !self
            .forward_control(carrier, "forward", &remote, server.path())
            .await
        {
            // The socket here goes with `server`.
            return Err(HostHooksProblem::ForwardRefused);
        }
        // Which one it is: another one at its place later is not Mimir's.
        let which = self
            .side_on(carrier, CHECK_HOOK_SOCKET, &[remote.as_str()], None)
            .await
            .unwrap_or_default();
        Ok(Forwarded {
            remote,
            which,
            server,
        })
    }

    /// Ends the forwarding of the socket of the hooks (see
    /// [`Host::stop_hooks`]).
    async fn stop_hooks_now(&self, remove_directory: bool) {
        let _turn = self.hook_turn.lock().await;
        let (carrier, state) = {
            let mut forwarding = self.forwarding();
            forwarding.master = None;
            forwarding.checked = None;
            (forwarding.carrier.take(), forwarding.state.take())
        };
        // Only this device's socket; with the directory also one of the
        // name the earlier build gave every device alike. The directory
        // goes only if nothing else is in it.
        let name = self
            .serving
            .as_ref()
            .map(|serving| socket_name(&self.profile.id, &serving.device))
            .unwrap_or_default();
        let (how, old) = if remove_directory {
            ("dir", old_socket_name(&self.profile.id))
        } else {
            ("socket", String::new())
        };
        let directory = remote_hooks::remote_directory();
        let words = [directory.as_str(), name.as_str(), how, old.as_str()];
        match (carrier, state) {
            (Some(carrier), Some(Ok(forwarded))) => {
                let (remote, local) = (&forwarded.remote, forwarded.server.path());
                let _ = self.forward_control(carrier, "cancel", remote, local).await;
                let _ = self
                    .side_on(carrier, REMOVE_HOOK_SOCKET, &words, None)
                    .await;
                // The socket here goes with it.
                drop(forwarded);
            }
            _ if remove_directory => {
                let _ = self.side(REMOVE_HOOK_SOCKET, &words, None).await;
            }
            _ => {}
        }
    }

    /// The id of the profile this host belongs to.
    pub(crate) fn profile_id(&self) -> &str {
        &self.profile.id
    }

    /// What the shared connections of this host are called. Another host
    /// value with the same name shares them.
    pub(crate) fn connection_name(&self) -> &str {
        &self.connections
    }

    /// One of the shared connections of this host, if this run made it.
    fn own(&self, carrier: usize) -> Option<Arc<OwnConnection>> {
        own_connection::of(&self.connections, carrier)
    }

    /// The `ControlPath` of every call over one of the shared connections:
    /// the shells of the panes, the side channel, the requests to its
    /// master. The one place it comes from. It leads to a connection this
    /// run is proved to have made, or nowhere (finding R11 of the seventh
    /// review; [`own_connection`]).
    fn way_over(&self, carrier: usize) -> String {
        self.own(carrier)
            .map_or_else(|| NO_CONNECTION.to_owned(), |own| own.way())
    }

    /// The path for the socket of a new login, with the number of its
    /// connection: a new one for every login, with an end nobody can know
    /// before its `ssh` runs.
    fn new_socket(&self, carrier: usize) -> Result<String, HostError> {
        let end = self.connections.len().saturating_sub(NUMBERED_LENGTH);
        let before = self
            .connections
            .get(..end)
            .filter(|_| carrier < MAX_CONNECTIONS)
            .ok_or_else(|| invalid("the host has no more connections"))?;
        let random = random_part().ok_or_else(|| invalid(NO_RANDOM))?;
        let path = format!("{before}{}", numbered(&random, carrier));
        // Nobody can have made one there by chance.
        if std::fs::symlink_metadata(&path).is_ok() {
            return Err(HostError::Unreached(ConnectFailure::ConnectionNotOurs));
        }
        Ok(path)
    }

    /// What the login of this host starts with, with this path for the
    /// socket of its connection. A profile with a key in the vault never
    /// forwards an agent, on no call: also a session over the shared
    /// connection would otherwise ask for it as the user's settings say.
    fn options_on(&self, control_path: &str) -> Vec<OsString> {
        let mut options = self.options_with(control_path, true);
        self.no_forward_of_vault_key(&mut options);
        options
    }

    /// What Mimir adds against the forwarding of an agent: a profile with
    /// a key in the vault never forwards one.
    fn no_forward_of_vault_key(&self, options: &mut Vec<OsString>) {
        if matches!(self.profile.login, SshLogin::VaultKey { .. }) {
            option(options, "ForwardAgent", "no");
        }
    }

    /// What every `ssh` starts with that rides on one of the shared
    /// connections: the shell of a pane without tmux, the tmux client of a
    /// pane with a session, and every command and file of the side
    /// channel. This is the one place such a call is built
    /// (`docs/SPEC.md`, "Nur die Anmeldung meldet sich an").
    ///
    /// Such a call never makes a connection and never logs in: if the
    /// master of the connection is gone, it fails at once. Only the one
    /// login in a terminal ([`SshHost::connect_with_ticket`]) authenticates,
    /// with the chosen key, the private configuration of a login, the
    /// password helper and the log of the logins; a call that rode past
    /// the master would have none of them. [`RIDING`] stands first,
    /// because `ssh` takes the first value it is given for an option; the
    /// key file of the profile is left out, as the call offers no key.
    fn riding(&self, carrier: usize) -> Vec<OsString> {
        let mut options: Vec<OsString> = RIDING.iter().map(OsString::from).collect();
        options.extend(self.options_with(&self.way_over(carrier), false));
        self.no_forward_of_vault_key(&mut options);
        options
    }

    /// Whether the socket of one of the shared connections is there, the
    /// one this run made, asked without touching it (see
    /// [`SshHost::seems_connected`]).
    fn socket_there(&self, carrier: usize) -> bool {
        self.own(carrier).is_some_and(|own| own.at_its_path())
    }

    /// The same without what Mimir adds against the forwarding of an
    /// agent, as `ssh -G` is asked, which is to say what the user's
    /// settings do. With the key file of the profile or without it
    /// (`key_file`): without, for `ssh -G` to say which keys the user's
    /// settings add ([`SshHost::configured_for_login`]).
    fn options_with(&self, control_path: &str, key_file: bool) -> Vec<OsString> {
        let mut options = Vec::new();
        if let Some(config) = &self.client.config {
            options.push("-F".into());
            options.push(config.into());
        }
        option(&mut options, "ControlPath", control_path);
        option(&mut options, "ConnectTimeout", CONNECT_TIMEOUT);
        option(&mut options, "ServerAliveInterval", ALIVE_INTERVAL);
        option(&mut options, "ServerAliveCountMax", ALIVE_COUNT);
        if let Some(known_hosts) = &self.client.known_hosts {
            option(
                &mut options,
                "UserKnownHostsFile",
                &known_hosts.to_string_lossy(),
            );
        }
        // Checked when the host was made.
        if let Ok(Some(global)) = self.client.global_known_hosts() {
            option(&mut options, "GlobalKnownHostsFile", &global);
        }
        if !self.client.agent {
            option(&mut options, "IdentityAgent", "none");
        }
        match self.profile.auth {
            // The key file the user chose, and no other key and no other
            // way to log in (docs/SPEC.md, "Nur der gewählte Schlüssel").
            // The agent may still hold it; `IdentitiesOnly` lets it offer
            // only this one.
            SshAuth::Key => {
                option(&mut options, "IdentitiesOnly", "yes");
                if key_file {
                    options.push("-i".into());
                    options.push((&self.profile.key_path).into());
                }
                crate::ssh_keys::only_this_key(&mut options);
            }
            SshAuth::Password => {
                option(
                    &mut options,
                    "PreferredAuthentications",
                    "password,keyboard-interactive",
                );
                option(&mut options, "PubkeyAuthentication", "no");
            }
            // The agent, hardware keys, and what the user's own
            // configuration says.
            SshAuth::Agent => {}
        }
        options.push("-p".into());
        options.push(self.profile.port.to_string().into());
        options.push("-l".into());
        options.push((&self.profile.user).into());
        options
    }

    /// What a call of `ssh` starts with that may make the connection: it
    /// is shared, it stays for a while after its last user, and it goes
    /// through the jump host if the profile has one. Only such a call
    /// knows the way through the jump host; every other call is told that
    /// there is no way but the shared connection ([`SshHost::riding`]).
    ///
    /// Only the login ([`SshHost::connect_with_ticket`]) and `ssh -G` for
    /// what that login would be use it; never a session.
    ///
    /// `yes` and not `auto`: with `auto` an `ssh` that finds a socket at its
    /// path rides on it, whoever made it. With `yes` it never does; it logs
    /// in, and [`own_connection::watched`] sees that the socket there is not
    /// its own.
    fn making(&self) -> Vec<OsString> {
        let mut options = Vec::new();
        option(&mut options, "ControlMaster", "yes");
        option(&mut options, "ControlPersist", PERSIST);
        if let Some(jump) = &self.jump {
            option(&mut options, "ProxyCommand", jump);
        }
        options
    }

    /// `ssh` in a terminal, with these arguments after the usual ones.
    ///
    /// `outlives_terminal` is for the `ssh` that makes the shared
    /// connection and then leaves it in the background: it is started with
    /// the hangup signal ignored. Without that the connection is lost now
    /// and then. `ssh` goes into the background by starting a copy of
    /// itself and ending; it is the first program of its terminal, so its
    /// end hangs up the terminal, and the hangup signal reaches the copy
    /// if that has not left the terminal yet (probe 9: 20 of 30 lost under
    /// load, none with the signal ignored).
    ///
    /// `environment` goes into the environment of this `ssh` alone: the
    /// password helper of a login (`crate::askpass::Ticket::environment`).
    /// The number of the `ssh` comes back beside the terminal, which
    /// forgets it.
    ///
    /// `first` stands before every other option: the key of a login with
    /// a key of Mimir's (`crate::key_login`). `ssh` takes the first value
    /// it is given for an option, so nothing of the usual options can
    /// stand in its way. `options` follow: those of the login, or those of
    /// a call that rides on the shared connection ([`SshHost::riding`]).
    fn spawn_in_terminal(
        &self,
        first: &[OsString],
        options: Vec<OsString>,
        arguments: Vec<OsString>,
        size: PtySize,
        outlives_terminal: bool,
        environment: &[(&str, OsString)],
    ) -> Result<(Pty, mpsc::Receiver<PtyEvent>, Option<u32>), HostError> {
        let start = if outlives_terminal {
            // A signal that is ignored stays ignored in the program that
            // takes the place of this shell. Its words are arguments of
            // their own: the shell reads none of them.
            PtyCommand::new("/bin/sh")
                .arg("-c")
                .arg(IGNORE_HANGUP)
                .arg("mimir")
                .arg(&self.client.program)
        } else {
            PtyCommand::new(&self.client.program)
        };
        let start = self.client.terminal_process(start);
        let command = first
            .iter()
            .cloned()
            .chain(options)
            .chain(arguments)
            .fold(start, |command, word| command.arg(word))
            .env("TERM", "xterm-256color");
        let command = environment
            .iter()
            .fold(command, |command, (name, value)| command.env(name, value));
        let (pty, events) =
            Pty::spawn(command, size).map_err(|failure| HostError::Spawn(failure.to_string()))?;
        let ssh = pty.process_id();
        // The program in this terminal is `ssh`, a process of this
        // machine. Its number says nothing about what runs on the host,
        // and nobody may look for it among the processes there.
        Ok((pty.without_process_id(), events, ssh))
    }

    /// A session of Mimir's own tmux server on the host: started if there
    /// is none of that name, entered if there is. The tmux client runs
    /// over the shared connection and never makes one: without it the
    /// session ends at once, and nobody is asked for anything.
    ///
    /// With `hooks` a new session gets the mark of its pane and the socket
    /// of the hooks in its environment; a session that is there keeps the
    /// environment it has.
    fn open_in_tmux(
        &self,
        carrier: usize,
        session: &str,
        spec: SessionSpec,
        hooks: Option<(&PaneMark, &str)>,
    ) -> Result<Session, HostError> {
        let mut transport: Vec<OsString> = vec![(&self.client.program).into()];
        transport.extend(self.riding(carrier));
        transport.extend(["-T", "--"].map(OsString::from));
        transport.push((&self.profile.host).into());
        let mut tmux = TmuxCommand::new(session, Arc::clone(&self.gate))
            .history_limit(spec.scrollback)
            .env("COLORTERM", "truecolor")
            .env("TERM_PROGRAM", "mimir")
            .env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"))
            .via(transport)
            .transport_withholds(self.client.withheld());
        if let Some((mark, socket)) = hooks {
            tmux = tmux
                .env(crate::pane_mark::VARIABLE, mark.as_str())
                .env(crate::hooks::SOCKET_VARIABLE, socket);
        }
        if let Some(command) = spec.command {
            tmux = tmux.program(command);
        }
        if let Some(directory) = spec.directory {
            tmux = tmux.current_dir(directory);
        }
        let (tmux, events) = Tmux::spawn(tmux, spec.size).map_err(|failure| match failure {
            TmuxError::NotFound { .. } | TmuxError::Spawn { .. } => {
                HostError::Spawn(failure.to_string())
            }
            _ => invalid(failure.to_string()),
        })?;
        Ok(Session::new(Backend::Tmux(tmux), events))
    }

    /// A question to one of the shared connections (`ssh -O`), answered
    /// by its exit code.
    async fn control(&self, carrier: usize, what: &str) -> bool {
        let mut ssh = self.to_master(carrier, self.client.config.as_deref());
        ssh.args(["-O", what, "--"])
            .arg(&self.profile.host)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let done = matches!(
            timeout(CHECK_PATIENCE, spawn::status(&mut ssh)).await,
            Ok(Ok(status)) if status.success()
        );
        // A master that has ended took its socket along: nothing is kept
        // for it any more.
        if !done {
            if let Some(ended) = self.own(carrier).filter(|own| !own.at_its_path()) {
                own_connection::forget(&self.connections, carrier, &ended);
            }
        }
        done
    }

    /// Whether the session of a pane on this host asks for the forwarding of
    /// the user's agent, as `ssh -G` says with the words such a session is
    /// started with: then every program there can log in elsewhere with the
    /// user's keys while the pane is open. Asked anew every
    /// [`FORWARD_INTERVAL`]; reads the settings and connects to nothing.
    /// `false` where `ssh -G` could not be asked: this is a warning about
    /// what is known.
    pub(crate) async fn forwards_agent(&self) -> bool {
        let mut asked = self.agent_forward.lock().await;
        if let Some((at, forwards)) = *asked {
            if at.elapsed() < FORWARD_INTERVAL {
                return forwards;
            }
        }
        let forwards = dump_by(self.client.process(), self.riding(0), &self.profile.host)
            .await
            .is_some_and(|dump| crate::ssh_keys::config_forwards_agent(&dump));
        *asked = Some((Instant::now(), forwards));
        forwards
    }

    /// Whether the first shared connection stands.
    pub async fn connected(&self) -> bool {
        self.control(0, "check").await
    }

    /// Whether the first shared connection seems to stand, asked without
    /// touching it: its socket is there. `ssh -O check` is a client of the
    /// connection and starts its while (`ControlPersist`) anew, so asking
    /// it on a clock would keep a connection nobody uses open for ever
    /// (seen in the test `a_connection_nobody_uses_ends_while_mimir_asks_whether_it_stands`).
    /// A socket left behind by a connection that was killed counts as
    /// standing until something uses it and fails; nothing logs in on that.
    pub fn seems_connected(&self) -> bool {
        self.socket_there(0)
    }

    /// The shared connections this host may have by now: the first, and
    /// every one a place was taken on.
    fn carriers(&self) -> usize {
        self.carriers
            .lock()
            .map_or(1, |carriers| carriers.taken.len().max(1))
    }

    /// The turn of one pane on its way to this host: from taking its
    /// place to opening its session. The others wait, so that what a
    /// connection is asked about its room is true when it is used.
    pub async fn turn(&self) -> tokio::sync::OwnedMutexGuard<()> {
        Arc::clone(&self.turn).lock_owned().await
    }

    /// Whether the connection of a place stands.
    pub async fn stands(&self, place: &Place) -> bool {
        self.control(place.carrier, "check").await
    }

    /// Takes a place for a session that stays: on the first shared
    /// connection that has room for it and for a question beside it. A
    /// connection that does not stand yet has room; whoever takes the
    /// place makes it.
    ///
    /// How much a connection takes is the server's to say. Mimir starts
    /// from what a server allows unless told otherwise and asks the
    /// connection itself before it trusts that: a server that allows less
    /// is found out here, not by a pane that fails.
    pub async fn place(&self) -> Result<Place, HostError> {
        for carrier in 0..MAX_CONNECTIONS {
            let taken = {
                let mut carriers = self.carriers.lock().map_err(|_| broken())?;
                if carriers.taken.len() <= carrier {
                    carriers.taken.resize(carrier + 1, 0);
                }
                if carriers.taken[carrier] >= carriers.limit {
                    continue;
                }
                // Taken before the connection is asked, so that nobody
                // else takes it in the meantime.
                carriers.taken[carrier] += 1;
                carriers.taken[carrier]
            };
            let place = Place {
                carrier,
                carriers: Arc::clone(&self.carriers),
            };
            if !self.control(carrier, "check").await {
                return Ok(place);
            }
            let mut room = self.room(carrier).await;
            if room < 2 {
                // Something else may have been asked at that moment: only
                // a second look counts.
                tokio::time::sleep(Duration::from_millis(200)).await;
                room = self.room(carrier).await;
            }
            // Alone on a connection the session takes the one place a
            // strict server gives; nothing can be asked beside it then.
            if room >= 2 || (room == 1 && taken == 1) {
                return Ok(place);
            }
            // The server allows less than Mimir thought: what stays on
            // this connection now is all it takes.
            drop(place);
            let mut carriers = self.carriers.lock().map_err(|_| broken())?;
            carriers.limit = carriers.limit.min((taken - 1).max(1));
        }
        Err(HostError::Spawn(
            "the host has no room for one more session".into(),
        ))
    }

    /// Takes a place by Mimir's own count alone, without asking the
    /// connection.
    fn place_by_count(&self) -> Result<Place, HostError> {
        let mut carriers = self.carriers.lock().map_err(|_| broken())?;
        let limit = carriers.limit;
        let carrier = match carriers.taken.iter().position(|taken| *taken < limit) {
            Some(carrier) => carrier,
            None => {
                carriers.taken.push(0);
                carriers.taken.len() - 1
            }
        };
        carriers.taken[carrier] += 1;
        Ok(Place {
            carrier,
            carriers: Arc::clone(&self.carriers),
        })
    }

    /// Whether the pane of this start is isolated when its shell starts:
    /// the profile is a server, whose panes all begin so (`docs/SPEC.md`,
    /// "Wofür ein Profil ist"), or the user had isolated the pane of the
    /// session ([`SessionSpec::isolated`]). Its shell keeps its history in
    /// no file ([`before_shell`]).
    fn starts_isolated(&self, spec: &SessionSpec) -> bool {
        self.profile.purpose == Some(SshPurpose::Server) || spec.isolated
    }

    /// A program in a terminal on the host, at the place that was taken
    /// for it; the user's shell if none is named. The place is the
    /// caller's to keep until the session has ended.
    pub fn open_at(&self, place: &Place, spec: SessionSpec) -> Result<Session, HostError> {
        self.open_with_mark(place, spec, None)
    }

    /// The same, and without a session the program gets the mark of its
    /// pane in its environment ([`crate::pane_mark`]), whichever way the
    /// profile starts the shell: by it the host finds the shell of the pane
    /// again ([`Host::marked_shell`]). A session in tmux gets no mark: tmux
    /// says what runs in it.
    ///
    /// While the socket of the hooks of the host is forwarded
    /// ([`Host::start_hooks`]), the program gets its path as well
    /// (`MIMIR_HOOK_SOCKET`), and so does a new session in tmux, with the
    /// mark: the hooks of the agents in it name the mark.
    pub fn open_with_mark(
        &self,
        place: &Place,
        spec: SessionSpec,
        mark: Option<&PaneMark>,
    ) -> Result<Session, HostError> {
        self.open_marked(place, spec, mark)
            .map(|(session, _)| session)
    }

    /// [`SshHost::open_with_mark`], and the number of the `ssh` that
    /// carries the terminal of a pane without a session.
    fn open_marked(
        &self,
        place: &Place,
        mut spec: SessionSpec,
        mark: Option<&PaneMark>,
    ) -> Result<(Session, Option<u32>), HostError> {
        // The shell of the pane is started the way the profile says, and
        // without a history file where the pane is isolated. A program
        // that was named is started as it was named, and a session that is
        // there already has its shell.
        let isolated = self.starts_isolated(&spec);
        spec.command = shell_program(spec.command.take(), self.profile.shell, isolated);
        // Only a mark of the one form reaches the host, whoever made it. A
        // shell without one cannot be found again, which is no harm.
        let mark = mark.and_then(|mark| PaneMark::parse(mark.as_str()));
        // The socket of the hooks goes only with a mark: without one no
        // hook could name its pane.
        let hooks = mark.as_ref().and(self.hook_socket_now());
        if let Some(session) = spec.session.clone() {
            let with = mark.as_ref().zip(hooks.as_deref());
            return self
                .open_in_tmux(place.carrier, &session, spec, with)
                .map(|session| (session, None));
        }
        let directory = match &spec.directory {
            Some(directory) => directory
                .to_str()
                .ok_or_else(|| invalid("the directory is not text"))?,
            None => "",
        };
        let remote = match (&spec.command, &mark, &hooks) {
            (Some(command), _, _) if command.is_empty() => {
                return Err(invalid("the command is empty"))
            }
            (Some(command), None, _) => {
                let mut arguments = vec![directory];
                arguments.extend(command.iter().map(String::as_str));
                Some(remote_command(START, &arguments)?)
            }
            (Some(command), Some(mark), None) => {
                let mut arguments = vec![mark.as_str(), directory];
                arguments.extend(command.iter().map(String::as_str));
                Some(remote_command(MARKED_START, &arguments)?)
            }
            (Some(command), Some(mark), Some(socket)) => {
                let mut arguments = vec![mark.as_str(), socket.as_str(), directory];
                arguments.extend(command.iter().map(String::as_str));
                Some(remote_command(HOOKED_START, &arguments)?)
            }
            // The login shell, started by Mimir and not by `sshd`, so that
            // the mark is in its environment.
            (None, Some(mark), None) => {
                Some(remote_command(MARKED_SHELL, &[mark.as_str(), directory])?)
            }
            (None, Some(mark), Some(socket)) => {
                let arguments = [mark.as_str(), socket.as_str(), directory];
                Some(remote_command(HOOKED_SHELL, &arguments)?)
            }
            (None, None, _) if directory.is_empty() => None,
            (None, None, _) => Some(remote_command(SHELL_IN, &[directory])?),
        };
        // The shell rides on the shared connection and never logs in by
        // itself (`docs/SPEC.md`, "Nur die Anmeldung meldet sich an"). A
        // connection whose socket is gone is said in Mimir's words before
        // anything starts; one that goes in the moment between fails in
        // `ssh` and the pane says the same when it ends.
        if !self.socket_there(place.carrier) {
            return Err(master_gone());
        }
        // A terminal on the host, also for a named program. Every byte is
        // for that program: without `-e none` a `~.` at the start of a
        // line, typed, pasted or in the settings, ends the session.
        let mut arguments: Vec<OsString> =
            ["-tt", "-e", "none", "--"].map(OsString::from).to_vec();
        arguments.push((&self.profile.host).into());
        arguments.extend(remote.map(OsString::from));
        // This one stays for as long as its program runs and has to end
        // with its terminal.
        let options = self.riding(place.carrier);
        let (pty, events, ssh) =
            self.spawn_in_terminal(&[], options, arguments, spec.size, false, &[])?;
        Ok((Session::new(Backend::Pty(pty), events), ssh))
    }

    /// A shell on the host with the user's own settings in the place of
    /// the host's, at the place that was taken for it. The settings travel
    /// with the start of the shell; no file is made on the host. Only
    /// bash reads settings this way.
    ///
    /// They are never a word of a command, which every user of the host
    /// could read in the list of its processes (finding M17). Without a
    /// session they are the first input of the terminal. With one they
    /// wait in a buffer of Mimir's tmux server, read from the input of the
    /// command that puts them there, until the shell of the session has
    /// read them.
    ///
    /// Without a session the shell gets the mark, as with
    /// [`Self::open_with_mark`].
    pub async fn open_with_settings(
        &self,
        place: &Place,
        spec: SessionSpec,
        settings: &str,
        mark: Option<&PaneMark>,
    ) -> Result<Session, HostError> {
        if settings.len() > MAX_SHELL_SETTINGS {
            return Err(invalid(format!(
                "the file with the shell settings is larger than {MAX_SHELL_SETTINGS} bytes"
            )));
        }
        if settings.contains('\0') {
            return Err(invalid(
                "the file with the shell settings has a NUL character",
            ));
        }
        // Nothing of the host's settings is in the way of the user's own:
        // the shell starts as a clean one does, and then reads them.
        // The bash that only starts the shell reads no settings either:
        // one that is run through `sshd` without a terminal of its own
        // would read `~/.bashrc` of the host otherwise.
        let isolated = self.starts_isolated(&spec);
        let own = |script: &str, word: &str| own_program(script, word, isolated);
        let Some(session) = spec.session.clone() else {
            let command = own(OWN_SHELL, &settings.len().to_string());
            let spec = SessionSpec {
                command: Some(command),
                ..spec
            };
            let (session, ssh) = self.open_marked(place, spec, mark)?;
            return hand_over_settings(session, ssh, settings).await;
        };
        check_session(&session).map_err(|failure| invalid(failure.to_string()))?;
        // tmux makes no buffer of nothing: an empty line stands before.
        let input = format!("\n{settings}").into_bytes();
        let carried = self
            .side(SETTINGS_LOAD, &[&session], Some(input))
            .await
            .map(|_| ());
        let spec = SessionSpec {
            command: Some(own(OWN_SHELL_IN_TMUX, &session)),
            ..spec
        };
        // A new session gets the mark and the socket of the hooks while
        // they are forwarded, as without own settings.
        let opened = carried.and_then(|()| self.open_with_mark(place, spec, mark));
        if opened.is_err() {
            // Nothing of the settings stays on the host without a shell
            // that reads them.
            let _ = self.side(SETTINGS_DROP, &[&session], None).await;
        }
        opened
    }

    /// How many more sessions a shared connection takes right now: none,
    /// one, or two and more.
    async fn room(&self, carrier: usize) -> usize {
        let Ok(remote) = remote_command(HOLD, &[]) else {
            return 0;
        };
        let mut ssh = self.client.process();
        ssh.args(self.riding(carrier))
            .args(["-T", "--"])
            .arg(&self.profile.host)
            .arg(remote)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let Ok(mut holder) = spawn::start(&mut ssh) else {
            return 0;
        };
        let Some(mut stdout) = holder.stdout.take() else {
            return 0;
        };
        let mut said = [0_u8; 5];
        let held = matches!(
            timeout(CHECK_PATIENCE, stdout.read_exact(&mut said)).await,
            Ok(Ok(_)) if &said == b"held\n"
        );
        if !held {
            return 0;
        }
        // While that session is held: is there room for another?
        let another = self.side_on(carrier, RUN, &["true"], None).await.is_ok();
        // Letting go of its input ends the held session.
        drop(holder.stdin.take());
        let _ = timeout(CHECK_PATIENCE, holder.wait()).await;
        if another {
            2
        } else {
            1
        }
    }

    /// Makes the shared connection, in a terminal: what `ssh` asks is shown
    /// there, and what the user types goes to `ssh`. The session ends with
    /// code 0 when the connection stands, and with `ssh`'s own words and
    /// code otherwise. A connection that stands already is not made again.
    ///
    /// Two calls at the same time make one connection: the second waits
    /// for the first to end.
    pub async fn connect(&self, size: PtySize) -> Result<Session, HostError> {
        self.connect_on(0, size, None, None, &KeysWay::default())
            .await
    }

    /// The hosts whose keys `ssh` checks on the way: this one and its jump
    /// host.
    pub(crate) fn places(&self) -> Vec<crate::host_keys::Place> {
        crate::host_keys::places_of(&self.profile)
    }

    /// The key this host (or its jump host) sent at the last attempt in the
    /// place of the known one, if that is how the attempt ended.
    pub(crate) fn changed_key(&self) -> Option<crate::connect_failure::ChangedKey> {
        self.changed_key
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Why a connection was not made, in Mimir's words: from what the
    /// `ssh` of [`SshHost::connect_for`] printed and how it ended, and
    /// nothing else (`crate::connect_failure`). `None` if it was made.
    ///
    /// For a profile that logs in through the agent, a refused login where
    /// `SSH_AUTH_SOCK` names no socket says that there is no agent. That is
    /// only looked at: nothing connects to the agent for it.
    pub fn connect_failure(&self, output: &[u8], exit: Exit) -> Option<ConnectFailure> {
        // Said by what Mimir found beside this `ssh`, not by its words.
        if exit != Exit::Code(0) && self.foreign.load(Ordering::SeqCst) {
            return Some(ConnectFailure::ConnectionNotOurs);
        }
        let failure = crate::connect_failure::classify(output, exit, self.profile.auth)?;
        // What the last attempt found counts: another end of it says
        // nothing of a changed key any more.
        let (failure, changed) = match failure {
            ConnectFailure::HostKeyChanged { fingerprint, .. } => {
                let attempt = self
                    .attempt
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let changed = attempt.changed(crate::connect_failure::changed_key(output));
                let failure = match &changed {
                    Some(changed) => ConnectFailure::HostKeyChanged {
                        fingerprint: Some(changed.fingerprint.clone()),
                        told_by: changed.told_by,
                    },
                    // A block without a name Mimir reads: its fingerprint is
                    // shown only where nobody but `ssh` could write it.
                    None => ConnectFailure::HostKeyChanged {
                        fingerprint: fingerprint.filter(|_| attempt.is_direct()),
                        told_by: KeyToldBy::Terminal,
                    },
                };
                (failure, changed)
            }
            other => (other, None),
        };
        *self
            .changed_key
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = changed;
        // A profile with a key of Mimir's has no agent of the user in its
        // login: a refused login means that the host does not take that
        // key.
        if self.profile.login.key().is_some() {
            return Some(match failure {
                ConnectFailure::LoginRefused { .. } => ConnectFailure::KeyLogin {
                    problem: KeyLoginProblem::Refused,
                },
                other => other,
            });
        }
        if !self.client.agent || self.profile.auth != SshAuth::Agent {
            return Some(failure);
        }
        let socket = std::env::var_os("SSH_AUTH_SOCK");
        let missing = crate::connect_failure::agent_missing(socket.as_deref());
        Some(crate::connect_failure::without_agent(failure, missing))
    }

    /// Makes the shared connection of a place, the same way.
    pub async fn connect_for(&self, place: &Place, size: PtySize) -> Result<Session, HostError> {
        self.connect_on(place.carrier, size, None, None, &KeysWay::default())
            .await
    }

    /// The same, with Mimir as the password helper of the `ssh` that makes
    /// the connection, if there is a ticket for its login
    /// (`crate::askpass`), and with the key of Mimir's the profile logs in
    /// with, if it names one (`crate::key_login`). Only that `ssh` gets
    /// them, and only when it makes the connection: one that stands asks
    /// nothing, and no key comes out of the vault for it.
    pub(crate) async fn connect_with_ticket(
        &self,
        place: &Place,
        size: PtySize,
        ticket: Option<&Ticket>,
        key: Option<&KeyLogin>,
        keys: &KeysWay,
    ) -> Result<Session, HostError> {
        self.connect_on(place.carrier, size, ticket, key, keys)
            .await
    }

    /// Whether the login of this profile is one with a chosen key (a key
    /// of Mimir's or the key file of the profile): such a login offers
    /// that key and nothing else, or does not start.
    pub(crate) fn chosen_key(&self) -> bool {
        self.profile.login.key().is_some() || self.profile.auth == SshAuth::Key
    }

    /// What the user's own SSH settings make of a login to this host, as
    /// `ssh -G` prints it with the options of a login and
    /// [`crate::ssh_keys::STAND_IN_KEY`] in the place of the chosen key:
    /// whether they forward the agent and which keys they add. `None` if
    /// `ssh -G` could not be asked. Reads the configuration and connects to
    /// nothing.
    async fn configured_for_login(&self, control_path: &str) -> Option<String> {
        let mut ssh = self.client.process();
        ssh.args(self.options_with(control_path, false))
            .args(self.making())
            .args([
                "-o",
                "IdentitiesOnly=yes",
                "-i",
                crate::ssh_keys::STAND_IN_KEY,
            ])
            .args(["-G", "--"])
            .arg(&self.profile.host)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let printed = timeout(CHECK_PATIENCE, spawn::output(&mut ssh))
            .await
            .ok()?
            .ok()?;
        if !printed.status.success() {
            return None;
        }
        String::from_utf8(printed.stdout).ok()
    }

    /// Whether the `ssh` of this client takes this value of
    /// `KnownHostsCommand` (OpenSSH 8.5 and later): `ssh -G` reads it and
    /// starts nothing. An `ssh` that does not know the option ends at once,
    /// here and not at the login.
    async fn takes_known_hosts_command(&self, command: &str) -> bool {
        let mut ssh = self.client.process();
        ssh.args(["-F", "/dev/null", "-o"])
            .arg(format!("KnownHostsCommand={command}"))
            .args(["-G", "--", "localhost"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        matches!(
            timeout(CHECK_PATIENCE, spawn::status(&mut ssh)).await,
            Ok(Ok(status)) if status.success()
        )
    }

    /// The configuration for a login with the chosen key alone, from the
    /// dump of `ssh -G` for this login (`crate::other_keys`): written, and
    /// read back with `ssh -G -F` to the same, or not used.
    async fn only_chosen(
        &self,
        control_path: &str,
        dump: &str,
        runtime: Option<&RuntimeDir>,
    ) -> Result<PrivateConfig, OnlyChosenBlocked> {
        let text = crate::other_keys::private_config(dump)?;
        let runtime = runtime.ok_or(OnlyChosenBlocked::NoPlace)?;
        let config =
            PrivateConfig::write(runtime, &text).map_err(|_| OnlyChosenBlocked::NoPlace)?;
        let mut ssh = self.client.process();
        ssh.arg("-F")
            .arg(config.path())
            .args(without_config(self.options_with(control_path, false)))
            .args(self.making())
            .args([
                "-o",
                "IdentitiesOnly=yes",
                "-i",
                crate::ssh_keys::STAND_IN_KEY,
            ])
            .args(["-G", "--"])
            .arg(&self.profile.host)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let read_back = match timeout(CHECK_PATIENCE, spawn::output(&mut ssh)).await {
            Ok(Ok(printed)) if printed.status.success() => String::from_utf8(printed.stdout).ok(),
            _ => None,
        };
        match read_back {
            Some(back) if crate::other_keys::same_but_keys(dump, &back) => Ok(config),
            _ => Err(OnlyChosenBlocked::NotCarried),
        }
    }

    /// Whether the `ssh` to the jump host of the profile forwards an agent,
    /// as `ssh -G` says with the words it is started with (which name
    /// `ForwardAgent=no` themselves, [`jump_words_with`]): `Some(false)`
    /// without a jump host, `None` where `ssh -G` could not be asked.
    async fn jump_forwards_agent(&self) -> Option<bool> {
        let (Some(jump), Some(words)) = (&self.profile.jump, &self.jump_words) else {
            return Some(false);
        };
        let (program, options) = words.split_first()?;
        let options = options.iter().map(OsString::from).collect();
        let dump = dump_by(ssh_process(program, self.client.agent), options, &jump.host).await?;
        Some(crate::ssh_keys::config_forwards_agent(&dump))
    }

    /// Who may get a stored secret when the connection of this place is
    /// made: the `ssh` to the host if `own`, the one to the jump host if
    /// `jump` (and the profile has one). A hop is left out where the way
    /// of logging in asks for no secret (the agent), where `ssh -G` cannot
    /// be asked or says that host keys are not really checked
    /// ([`weakness_in`]): a host key that is not the known one must stop a
    /// connection before any secret is given. What was withheld for that
    /// comes back beside the hops, for the pane to say why
    /// ([`ConnectFailure::SecretWithheld`]).
    pub(crate) async fn login_hops(
        &self,
        place: &Place,
        own: bool,
        jump: bool,
        home: Option<&Path>,
    ) -> LoginHops {
        let mut found = LoginHops::default();
        if own {
            let profile = &self.profile;
            if let Some(asks) = asks_of(profile.auth, &profile.key_path, home) {
                let mut words = self.options_on(&self.way_over(place.carrier));
                words.extend(self.making());
                let configured = configured_by(self.client.process(), words, &profile.host).await;
                if let Some(configured) = found.checked(configured, false) {
                    found.hops.push(Hop {
                        slot: mimir_proto::SecretSlot::Login,
                        user: profile.user.clone(),
                        hosts: names_in_question(&configured, &profile.host),
                        asks,
                    });
                }
            }
        }
        let way = self.profile.jump.as_ref().zip(self.jump_words.as_ref());
        if let (true, Some((to_jump, words))) = (jump, way) {
            let user = if to_jump.user.is_empty() {
                &self.profile.user
            } else {
                &to_jump.user
            };
            let asks = asks_of(to_jump.auth, &to_jump.key_path, home);
            if let (Some(asks), Some((program, options))) = (asks, words.split_first()) {
                let options = options.iter().map(OsString::from).collect();
                let configured = configured_by(
                    ssh_process(program, self.client.agent),
                    options,
                    &to_jump.host,
                )
                .await;
                if let Some(configured) = found.checked(configured, true) {
                    found.hops.push(Hop {
                        slot: mimir_proto::SecretSlot::Jump,
                        user: user.clone(),
                        hosts: names_in_question(&configured, &to_jump.host),
                        asks,
                    });
                }
            }
        }
        found
    }

    async fn connect_on(
        &self,
        carrier: usize,
        size: PtySize,
        ticket: Option<&Ticket>,
        key: Option<&KeyLogin>,
        keys: &KeysWay,
    ) -> Result<Session, HostError> {
        let turn = Arc::clone(&self.connecting).lock_owned().await;
        let mut helper = None;
        // The key of the login, while `ssh` needs it.
        let mut held: Option<KeyHeld> = None;
        // The configuration of a login with the chosen key alone, and the
        // log of one that goes as the user's settings say: while `ssh`
        // needs them.
        let mut private: Option<PrivateConfig> = None;
        let mut login_log: Option<LoginLog> = None;
        // The way of this login, and what lets its `ssh` hand over the key
        // the host sends.
        let mut way = Way::of(None);
        let mut key_ticket: Option<KeyTicket> = None;
        self.foreign.store(false, Ordering::SeqCst);
        let stands = self.control(carrier, "check").await;
        let control_path = if stands {
            self.way_over(carrier)
        } else {
            self.new_socket(carrier)?
        };
        let arguments: Vec<OsString> = if stands {
            // Says that it stands, and ends.
            vec!["-O".into(), "check".into(), "--".into()]
        } else {
            helper = ticket;
            let wants_forward_check = key.is_some_and(KeyLogin::wants_forward_check);
            let configured = self.configured_for_login(&control_path).await;
            way = Way::of(configured.as_deref());
            // A login with a chosen key offers that key alone. If the
            // user's settings add another (`IdentityFile`), or cannot be
            // read, the user chooses in the pane what is to happen
            // (`crate::other_keys`); nothing starts before the answer, so
            // that no key comes out of the vault for it.
            if self.chosen_key()
                && configured
                    .as_deref()
                    .is_none_or(crate::ssh_keys::config_offers_other_keys)
            {
                let offered = configured.as_deref().map(offered_keys).unwrap_or_default();
                let ask = |blocked| {
                    Err(HostError::Unreached(ConnectFailure::OtherKeys {
                        offered: offered.clone(),
                        blocked,
                    }))
                };
                match (keys.answer, configured.as_deref()) {
                    (Some(OtherKeysAnswer::AsConfigured), _) => {
                        // Without a place for the log the login goes all
                        // the same, and which key got in is not known.
                        login_log = keys
                            .runtime
                            .as_ref()
                            .and_then(|runtime| LoginLog::open(runtime).ok());
                    }
                    (_, None) => return ask(Some(OnlyChosenBlocked::SettingsUnread)),
                    (Some(OtherKeysAnswer::OnlyChosen), Some(dump)) => {
                        match self
                            .only_chosen(&control_path, dump, keys.runtime.as_ref())
                            .await
                        {
                            Ok(config) => private = Some(config),
                            Err(blocked) => return ask(Some(blocked)),
                        }
                    }
                    (None, Some(dump)) => {
                        // Asked first whether the chosen key alone could
                        // be done here; nothing of it stays.
                        let blocked = self
                            .only_chosen(&control_path, dump, keys.runtime.as_ref())
                            .await
                            .err();
                        return ask(blocked);
                    }
                }
            }
            if let Some(key) = key {
                // The target's settings, and those the `ssh` to the jump
                // host reads for it (finding V4): forwarding to either, or
                // not known, and the key does not come out of the vault.
                let forwards = if wants_forward_check {
                    let target = configured
                        .as_deref()
                        .map(crate::ssh_keys::config_forwards_agent);
                    match (target, self.jump_forwards_agent().await) {
                        (Some(target), Some(jump)) => Some(target || jump),
                        _ => None,
                    }
                } else {
                    None
                };
                // Nothing falls back to another way: without the key there
                // is no login.
                held = Some(key.prepare(forwards).await.map_err(|_| {
                    HostError::Spawn(
                        "Mimir did not start the login with its SSH key; the pane says why"
                            .to_owned(),
                    )
                })?);
            }
            // Never in the place of a command of the user's own, and only
            // for an `ssh` that knows the option: another one would not
            // even start.
            if let Some(place) = keys.key_place.as_ref().filter(|_| !way.has_own_command) {
                if let Some(ticket) = place.issue() {
                    if self.takes_known_hosts_command(ticket.command()).await {
                        key_ticket = Some(ticket);
                    }
                }
            }
            let mut arguments = self.making();
            // No program on the host: with `ControlPersist` the
            // connection moves into the background after the login, and
            // this `ssh` ends with code 0.
            arguments.extend(["-N".into(), "--".into()]);
            arguments
        };
        let arguments = arguments
            .into_iter()
            .chain([OsString::from(&self.profile.host)])
            .collect();
        let mut environment = helper.map(Ticket::environment).unwrap_or_default();
        let mut first = held
            .as_ref()
            .map(KeyHeld::ssh_arguments)
            .unwrap_or_default();
        if let Some(config) = &private {
            first.extend(["-F".into(), config.path().as_os_str().to_owned()]);
        }
        if let Some(log) = &login_log {
            first.extend(log.ssh_arguments());
        }
        if let Some(ticket) = &key_ticket {
            option(&mut first, "KnownHostsCommand", ticket.command());
            environment.extend(ticket.environment());
        }
        *self
            .attempt
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Attempt {
            way,
            watch: key_ticket.as_ref().map(KeyTicket::watch),
        };
        // The paths the chosen key is given to `ssh` with: the key that got
        // in is the chosen one if `ssh` names one of them.
        let chosen = chosen_paths(&first, &self.profile, keys.home.as_deref());
        // A configuration of the login's own (`first` names it) stands in
        // the place of the usual one: `ssh` takes the last `-F`.
        let options = match &private {
            Some(_) => without_config(self.options_on(&control_path)),
            // A question to a master that stands, and nothing more.
            None if stands => self.riding(carrier),
            None => self.options_on(&control_path),
        };
        let (pty, mut events, ssh) =
            self.spawn_in_terminal(&first, options, arguments, size, true, &environment)?;
        // The connection counts only once its socket is seen to be the one
        // this `ssh` made.
        if !stands {
            let login = own_connection::Login {
                name: self.connections.clone(),
                carrier,
                path: PathBuf::from(&control_path),
                ssh,
                foreign: Arc::clone(&self.foreign),
            };
            events = own_connection::watched(events, login);
        }
        // Only what descends from this `ssh` gets an answer of the helper;
        // only this `ssh` itself one of the agent of the key.
        if let (Some(ticket), Some(ssh)) = (helper, ssh) {
            ticket.bind(ssh);
        }
        if let (Some(held), Some(ssh)) = (&held, ssh) {
            held.bind(ssh);
        }
        if let (Some(ticket), Some(ssh)) = (&key_ticket, ssh) {
            ticket.bind(ssh);
        }
        // The turn is kept until this attempt has ended, whoever reads it.
        let (forward, forwarded) = mpsc::channel(64);
        let record = keys.record.clone();
        tokio::spawn(async move {
            let _turn = turn;
            let mut held = held;
            let mut private = private;
            let mut login_log = login_log;
            let mut key_ticket = key_ticket;
            let mut reading = LogReading::default();
            let mut pending = Vec::new();
            loop {
                let event = match login_log.as_mut() {
                    Some(log) => {
                        let mut buffer = [0u8; 4096];
                        tokio::select! {
                            event = events.recv() => event,
                            read = log.receiver.read(&mut buffer) => {
                                if let Ok(read @ 1..) = read {
                                    pending.extend_from_slice(&buffer[..read]);
                                    let said = read_log_lines(&mut pending, &mut reading);
                                    if !said.is_empty()
                                        && forward.send(PtyEvent::Output(said)).await.is_err()
                                    {
                                        break;
                                    }
                                }
                                continue;
                            }
                        }
                    }
                    None => events.recv().await,
                };
                let Some(event) = event else {
                    break;
                };
                let ended = matches!(event, PtyEvent::Exited(_));
                // The connection stands (this `ssh` ends with 0 once the
                // master is in the background) or `ssh` has ended: the
                // file of the handle or the agent goes, before anyone
                // hears of the end.
                if ended {
                    drop(held.take());
                    drop(private.take());
                    drop(key_ticket.take());
                    if let Some(log) = login_log.take() {
                        // What `ssh` wrote before it ended is in the pipe.
                        let mut buffer = [0u8; 4096];
                        while let Ok(read @ 1..) = log.receiver.try_read(&mut buffer) {
                            pending.extend_from_slice(&buffer[..read]);
                        }
                        pending.push(b'\n');
                        let said = read_log_lines(&mut pending, &mut reading);
                        if !said.is_empty() {
                            let _ = forward.send(PtyEvent::Output(said)).await;
                        }
                        // The pipe goes now: the master in the background
                        // writes into nothing from here on.
                        drop(log);
                        if matches!(event, PtyEvent::Exited(Exit::Code(0))) {
                            let accepted = reading.accepted(&chosen);
                            if let Some(record) = &record {
                                record.accepted(&accepted).await;
                            }
                            let _ = forward.send(PtyEvent::LoggedIn(accepted)).await;
                        }
                    }
                }
                if forward.send(event).await.is_err() || ended {
                    break;
                }
            }
            drop(held);
        });
        Ok(Session::new(Backend::Pty(pty), forwarded))
    }

    /// Ends the shared connections and with them everything that runs
    /// over them. Programs in tmux sessions on the host go on. The socket
    /// of the hooks is taken off the host first, while the connection is
    /// still there, and only as long as the host answers soon: ending the
    /// connection is asked of the `ssh` on this machine and works also when
    /// the way to the host is stalled.
    pub async fn disconnect(&self) {
        let _ = timeout(LAST_WORDS_PATIENCE, self.stop_hooks_now(false)).await;
        // The forwards go with their connections. One that is just being
        // made is not waited for: it goes with them, too.
        if let Ok(mut forwards) = self.port_forwards.try_lock() {
            forwards.clear();
        }
        for carrier in 0..self.carriers() {
            self.control(carrier, "exit").await;
            let Some(own) = self.own(carrier) else {
                continue;
            };
            for _ in 0..40 {
                if !own.at_its_path() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            own_connection::forget(&self.connections, carrier, &own);
        }
    }

    /// Asks one of the shared connections to forward a port of this machine
    /// or to end that (`ssh -O forward|cancel -L`). Without a master there
    /// `ssh -O` ends at once with a failure and logs in nowhere.
    async fn port_control(&self, carrier: usize, what: &str, spec: &str) -> bool {
        let mut ssh = self.forward_request(carrier);
        ssh.args(["-O", what, "-L"])
            .arg(spec)
            .arg("--")
            .arg(&self.profile.host)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        matches!(
            timeout(CHECK_PATIENCE, spawn::status(&mut ssh)).await,
            Ok(Ok(status)) if status.success()
        )
    }

    /// Leaves out the forwards whose connection is gone: their master is
    /// not the one they were made on any more, and took them along.
    async fn prune_forwards(&self, open: &mut Vec<OpenForward>) {
        let mut standing = Vec::with_capacity(open.len());
        for forward in open.drain(..) {
            if self.master(forward.carrier).await == Some(forward.master) {
                standing.push(forward);
            }
        }
        *open = standing;
    }

    /// See [`Host::add_forward`].
    async fn add_port_forward(&self, forward: &PortForward) -> Result<(), ForwardProblem> {
        if forward.profile != self.profile.id {
            return Err(ForwardProblem::UnknownProfile);
        }
        if let Some(problem) = forward_problem(forward) {
            return Err(problem);
        }
        let mut open = self.port_forwards.lock().await;
        self.prune_forwards(&mut open).await;
        if open
            .iter()
            .any(|known| known.forward.local_port == forward.local_port)
        {
            return Err(ForwardProblem::PortTaken);
        }
        if open.len() >= MAX_FORWARDS_PER_PROFILE {
            return Err(ForwardProblem::TooMany);
        }
        // The first connection that stands; none is made for a forward.
        let mut standing = None;
        for carrier in 0..self.carriers() {
            if let Some(master) = self.master(carrier).await {
                standing = Some((carrier, master));
                break;
            }
        }
        let Some((carrier, master)) = standing else {
            return Err(ForwardProblem::NotConnected);
        };
        if !self
            .port_control(carrier, "forward", &local_spec(forward))
            .await
        {
            return Err(ForwardProblem::Refused);
        }
        open.push(OpenForward {
            forward: forward.clone(),
            carrier,
            master,
        });
        Ok(())
    }

    /// See [`Host::remove_forward`].
    async fn remove_port_forward(&self, local_port: u16) -> Result<(), ForwardProblem> {
        let mut open = self.port_forwards.lock().await;
        let Some(at) = open
            .iter()
            .position(|known| known.forward.local_port == local_port)
        else {
            return Err(ForwardProblem::NotForwarded);
        };
        let known = open[at].clone();
        // Gone with its connection already: nothing is left to end.
        if self.master(known.carrier).await != Some(known.master) {
            open.remove(at);
            return Ok(());
        }
        if !self
            .port_control(known.carrier, "cancel", &local_spec(&known.forward))
            .await
        {
            return Err(ForwardProblem::Refused);
        }
        open.remove(at);
        Ok(())
    }

    /// See [`Host::forwards`].
    async fn port_forwards_now(&self) -> Vec<PortForward> {
        let mut open = self.port_forwards.lock().await;
        self.prune_forwards(&mut open).await;
        open.iter().map(|known| known.forward.clone()).collect()
    }

    /// See [`Host::end_forwards`]. A forward whose connection is gone is
    /// gone with it; the others are ended one by one.
    async fn end_port_forwards(&self) {
        let mut open = self.port_forwards.lock().await;
        for known in open.drain(..) {
            if self.master(known.carrier).await == Some(known.master) {
                let _ = self
                    .port_control(known.carrier, "cancel", &local_spec(&known.forward))
                    .await;
            }
        }
    }

    /// Puts these bytes on the host as the file `to`, for its owner only,
    /// and gives back the whole path of the file there. A path that does
    /// not start with a slash is below the home on the host; directories
    /// that are missing are made, for the owner only.
    pub async fn put(&self, content: Vec<u8>, to: &str) -> Result<String, HostError> {
        if content.len() as u64 > MAX_UPLOAD {
            return Err(invalid(format!(
                "the file is larger than {MAX_UPLOAD} bytes"
            )));
        }
        let path = self.side(UPLOAD, &[to], Some(content)).await?;
        String::from_utf8(path).map_err(|_| invalid("the host named a path that is not text"))
    }

    /// Removes the pictures and files Mimir put on the host more than a
    /// week ago. What the user or a program put beside them stays.
    pub async fn sweep_uploads(&self) -> Result<(), HostError> {
        self.side(SWEEP, &[&upload_directory()], None)
            .await
            .map(|_| ())
    }

    /// Runs a script with its arguments on the host, beside the sessions,
    /// over a shared connection only: the first one that takes it.
    /// `input` is what the script reads.
    async fn side(
        &self,
        script: &str,
        arguments: &[&str],
        input: Option<Vec<u8>>,
    ) -> Result<Vec<u8>, HostError> {
        self.side_within(script, arguments, input, Most::Whole(MAX_OUTPUT))
            .await
    }

    /// The same, with a limit of its own on what the script gives back.
    async fn side_within(
        &self,
        script: &str,
        arguments: &[&str],
        input: Option<Vec<u8>>,
        most: Most,
    ) -> Result<Vec<u8>, HostError> {
        let mut last = HostError::NotConnected;
        for carrier in 0..self.carriers() {
            match self
                .side_on_within(carrier, script, arguments, input.clone(), most)
                .await
            {
                // `ssh` failed itself: this connection is not there or
                // has no room. Another one may.
                Err(failure @ (HostError::NotConnected | HostError::Failed(SSH_FAILED))) => {
                    // That a connection stands and has no room says more
                    // than that another one is not there.
                    if !matches!(last, HostError::Failed(_)) {
                        last = failure;
                    }
                }
                other => return other,
            }
        }
        Err(last)
    }

    /// The same over this one of the shared connections.
    async fn side_on(
        &self,
        carrier: usize,
        script: &str,
        arguments: &[&str],
        input: Option<Vec<u8>>,
    ) -> Result<Vec<u8>, HostError> {
        self.side_on_within(carrier, script, arguments, input, Most::Whole(MAX_OUTPUT))
            .await
    }

    /// The same over this one of the shared connections, with a limit of
    /// its own on what the script gives back.
    async fn side_on_within(
        &self,
        carrier: usize,
        script: &str,
        arguments: &[&str],
        input: Option<Vec<u8>>,
        most: Most,
    ) -> Result<Vec<u8>, HostError> {
        let remote = remote_command(script, arguments)?;
        let mut ssh = self.client.process();
        // Never the one that makes a connection, never a question, and if
        // the shared connection is not there, no way around it: the other
        // way to the host is a program that fails.
        ssh.args(self.riding(carrier))
            .args(["-T", "--"])
            .arg(&self.profile.host)
            .arg(remote)
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut child = spawn::start(&mut ssh)
            .map_err(|failure| HostError::Spawn(format!("cannot start ssh: {failure}")))?;
        let stdin = child.stdin.take();
        let mut stdout = child.stdout.take().expect("stdout is a pipe");
        let exchange = async {
            let write = async {
                if let (Some(mut stdin), Some(input)) = (stdin, input) {
                    // The host may stop reading; how it ended says why.
                    let _ = stdin.write_all(&input).await;
                    let _ = stdin.shutdown().await;
                }
            };
            let read = async {
                let mut output = Vec::new();
                // One byte more than is taken says that there is more.
                let limit = (most.bytes() as u64).saturating_add(1);
                let _ = (&mut stdout).take(limit).read_to_end(&mut output).await;
                output
            };
            let ((), mut output) = tokio::join!(write, read);
            if output.len() > most.bytes() {
                match most {
                    Most::Whole(bytes) => {
                        return Err(invalid(format!("the host sent more than {bytes} bytes")));
                    }
                    Most::Start(bytes) => {
                        // The start is what was asked for. The rest is not
                        // read: the command is cut off with its `ssh`, and
                        // how that ends says nothing.
                        output.truncate(bytes);
                        let _ = child.start_kill();
                        let _ = child.wait().await;
                        return Ok((output, Some(0)));
                    }
                }
            }
            let status = child
                .wait()
                .await
                .map_err(|failure| HostError::Spawn(format!("ssh did not end: {failure}")))?;
            Ok((output, status.code()))
        };
        let (output, code) = match timeout(SIDE_PATIENCE, exchange).await {
            Ok(result) => result?,
            Err(_) => return Err(HostError::Spawn("the host did not answer in time".into())),
        };
        match code {
            Some(0) => Ok(output),
            // `ssh` failed itself, unless the command chose this code.
            Some(SSH_FAILED) if !self.control(carrier, "check").await => {
                Err(HostError::NotConnected)
            }
            Some(code) => Err(HostError::Failed(code)),
            // A signal ended `ssh`.
            None => Err(HostError::Failed(-1)),
        }
    }
}

impl Host for SshHost {
    fn name(&self) -> String {
        self.profile.label()
    }

    fn capabilities(&self) -> Answer<'_, Capabilities> {
        Box::pin(async move {
            let mut stands = false;
            for carrier in 0..self.carriers() {
                stands = stands || self.control(carrier, "check").await;
            }
            if !stands {
                return Capabilities::default();
            }
            // One question for what the host has installed. A host that
            // does not answer it has neither.
            let installed = self.side(INSTALLED, &[], None).await.unwrap_or_default();
            let installed = String::from_utf8_lossy(&installed).into_owned();
            let (ps, tmux) = installed
                .split_once('\n')
                .unwrap_or((installed.as_str(), ""));
            // Asked, not assumed: the profile asks for them, the socket is
            // forwarded over a connection that stands, and the host has a
            // sender.
            let recorded = {
                let forwarding = self.forwarding();
                forwarding.carrier.zip(forwarding.master)
            };
            let hooks = self.hooks_wanted()
                && self.hooks_state().active()
                && match recorded {
                    Some((carrier, master)) => self.master(carrier).await == Some(master),
                    None => false,
                };
            Capabilities {
                // Sessions are kept by tmux on the host: without it
                // nothing is taken up again.
                resume: tmux_keeps_sessions(tmux),
                // What runs in a session is asked of `ps` on the host.
                processes: ps == "ps",
                read_files: true,
                upload: true,
                run: true,
                hooks,
                // Over the connection that stands, which this answer found.
                forward_ports: true,
            }
        })
    }

    fn hook_sender(&self) -> Answer<'_, Result<Option<HookSender>, HostError>> {
        Box::pin(async move {
            let most = Most::Whole(4096);
            let told = self.side_within(HOOK_SENDER, &[], None, most).await?;
            let sender = parse_sender(&told);
            self.forwarding().sender = sender.clone();
            Ok(sender)
        })
    }

    fn hook_checker(&self) -> Answer<'_, Result<Option<HookSender>, HostError>> {
        Box::pin(async move {
            let most = Most::Whole(4096);
            let told = self.side_within(HOOK_CHECKER, &[], None, most).await?;
            let checker = parse_sender(&told);
            self.forwarding().checker = checker.clone();
            Ok(checker)
        })
    }

    fn read_claude_settings(&self) -> Answer<'_, Result<HostSettings, HostError>> {
        Box::pin(async move {
            // The file and its backup, each at most a settings file, and
            // a few lines around them.
            let limit = usize::try_from(crate::claude_hooks::MAX_FILE_BYTES).unwrap_or(1 << 20);
            let most = Most::Whole(2 * limit + 8192);
            let words = [CLAUDE_DIRECTORY, SETTINGS_FILE];
            let told = self.side_within(READ_SETTINGS, &words, None, most).await?;
            parse_settings(&told).ok_or_else(|| {
                invalid("the host said something about its settings that is no answer")
            })
        })
    }

    fn write_claude_settings<'a>(
        &'a self,
        before: Option<&'a [u8]>,
        after: Option<&'a [u8]>,
    ) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async move {
            if before.is_none() && after.is_none() {
                return Ok(());
            }
            let old = before.map_or_else(|| "none".to_owned(), |bytes| bytes.len().to_string());
            let new = after.map_or_else(|| "delete".to_owned(), |bytes| bytes.len().to_string());
            let mut input = Vec::new();
            input.extend_from_slice(before.unwrap_or_default());
            input.extend_from_slice(after.unwrap_or_default());
            // The backup is the file as it was before Mimir: a file that
            // has entries of Mimir's never takes its place.
            let ours = before.is_some_and(crate::claude_hooks::has_entries_of_mimir);
            let backup = if ours { "keep" } else { "replace" };
            let words = [
                CLAUDE_DIRECTORY,
                SETTINGS_FILE,
                old.as_str(),
                new.as_str(),
                backup,
            ];
            match self.side(WRITE_SETTINGS, &words, Some(input)).await {
                Ok(_) => Ok(()),
                Err(HostError::Failed(46)) => Err(invalid(
                    "the settings file or ~/.claude on the host is a link: Mimir does not write it",
                )),
                Err(HostError::Failed(47)) => Err(invalid(
                    "the settings file, its backup or ~/.claude on the host is not what it should be",
                )),
                Err(HostError::Failed(CHANGED)) => Err(invalid(
                    "the settings file on the host changed since it was read: nothing was written",
                )),
                Err(HostError::Failed(49)) => Err(invalid(
                    "the settings file or ~/.claude on the host belongs to another user: Mimir does not write it",
                )),
                Err(HostError::Failed(50)) => Err(invalid(
                    "~/.claude on the host can be written by other users: Mimir does not write there (chmod go-w ~/.claude)",
                )),
                Err(HostError::Failed(LACKING)) => Err(HostError::NotSupported(
                    "write the settings file safely (cmp or mktemp is missing)",
                )),
                Err(other) => Err(other),
            }
        })
    }

    fn start_hooks(&self) -> Answer<'_, HostHooksForward> {
        Box::pin(self.start_hooks_now())
    }

    fn stop_hooks(&self, remove_directory: bool) -> Answer<'_, ()> {
        Box::pin(self.stop_hooks_now(remove_directory))
    }

    fn add_forward<'a>(
        &'a self,
        forward: &'a PortForward,
    ) -> Answer<'a, Result<(), ForwardProblem>> {
        Box::pin(self.add_port_forward(forward))
    }

    fn remove_forward(&self, local_port: u16) -> Answer<'_, Result<(), ForwardProblem>> {
        Box::pin(self.remove_port_forward(local_port))
    }

    fn forwards(&self) -> Answer<'_, Vec<PortForward>> {
        Box::pin(self.port_forwards_now())
    }

    fn end_forwards(&self) -> Answer<'_, ()> {
        Box::pin(self.end_port_forwards())
    }

    fn hooks_state(&self) -> HooksState {
        let forwarding = self.forwarding();
        let (socket, dropped) = match &forwarding.state {
            Some(Ok(forwarded)) => (Some(forwarded.remote.clone()), forwarded.server.dropped()),
            _ => (None, 0),
        };
        HooksState {
            forward: forward_of(&forwarding),
            sender: forwarding.sender.clone(),
            socket,
            dropped,
            checker: forwarding.checker.clone(),
            deadline_refused: forwarding.deadline_refused,
        }
    }

    /// A program in a terminal on the host; the user's shell if none is
    /// named. It rides on the shared connection, which the login
    /// ([`SshHost::connect`]) has made before; without it the program does
    /// not start, and nobody logs in for it.
    fn open(&self, spec: SessionSpec) -> Result<Session, HostError> {
        // Whoever asks this way did not ask the connection first: the
        // place is the first that is free by Mimir's own count.
        let place = self.place_by_count()?;
        let (backend, mut events) = self.open_at(&place, spec)?.into_parts();
        // The place is kept until the session has ended, whoever reads it.
        let (forward, forwarded) = mpsc::channel(64);
        tokio::spawn(async move {
            let _place = place;
            while let Some(event) = events.recv().await {
                let ended = matches!(event, PtyEvent::Exited(_));
                if forward.send(event).await.is_err() || ended {
                    break;
                }
            }
        });
        Ok(Session::new(backend, forwarded))
    }

    /// The sessions on Mimir's own tmux server on the host; none without
    /// the connection or without that server.
    fn sessions(&self) -> Answer<'_, Vec<String>> {
        Box::pin(async move {
            let Ok(listed) = self.side(SESSIONS, &[], None).await else {
                return Vec::new();
            };
            let mut sessions: Vec<String> = String::from_utf8_lossy(&listed)
                .lines()
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect();
            sessions.sort();
            sessions
        })
    }

    /// Asked over the shared connection only, like every question beside
    /// the sessions: without it the host is not reached.
    fn session_details(&self) -> Answer<'_, Result<SessionDetails, HostError>> {
        Box::pin(async move {
            match self.side(SESSION_DETAILS, &[], None).await {
                // What the host printed is data, read strictly.
                Ok(answer) => parse_session_details(&answer)
                    .ok_or_else(|| invalid("the host told of its sessions in no form Mimir reads")),
                Err(HostError::Failed(code)) if host_lacks(code) => {
                    Err(HostError::NotSupported("say more about its sessions"))
                }
                // tmux says no when its server is not there: no session.
                Err(HostError::Failed(code)) if code != SSH_FAILED => Ok(SessionDetails::default()),
                Err(other) => Err(other),
            }
        })
    }

    fn end_session<'a>(&'a self, name: &'a str) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async move {
            // The name goes into a tmux target: only a plain one may.
            check_session(name).map_err(|failure| invalid(failure.to_string()))?;
            // Not while a client of this program signs on to the server
            // there: tmux 3.3a can crash then and take every session with
            // it. The gate is held until the host has answered.
            let _ending = self.gate.ending().await;
            match self.side(END_SESSION, &[name], None).await {
                // tmux says no when the session or its server is not
                // there: then it is gone already, which is what was asked.
                Ok(_) | Err(HostError::Failed(_)) => Ok(()),
                Err(other) => Err(other),
            }
        })
    }

    /// Puts a local file on the host, for its owner only. A path that does
    /// not start with a slash is below the home on the host. Directories
    /// that are missing are made, for the owner only.
    fn upload<'a>(&'a self, from: &'a Path, to: &'a str) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async move {
            let unreadable =
                |failure: std::io::Error| invalid(format!("cannot read the file: {failure}"));
            let size = tokio::fs::metadata(from).await.map_err(unreadable)?.len();
            if size > MAX_UPLOAD {
                return Err(invalid(format!(
                    "the file is larger than {MAX_UPLOAD} bytes"
                )));
            }
            let content = tokio::fs::read(from).await.map_err(unreadable)?;
            self.put(content, to).await.map(|_| ())
        })
    }

    fn read_file<'a>(&'a self, path: &'a str) -> Answer<'a, Result<Vec<u8>, HostError>> {
        Box::pin(async move { self.side(READ, &[path], None).await })
    }

    /// Runs a command on the host and gives back what it printed. The
    /// words arrive as they are: no shell on the host takes them apart.
    fn run<'a>(&'a self, command: &'a [String]) -> Answer<'a, Result<Vec<u8>, HostError>> {
        Box::pin(async move {
            if command.is_empty() {
                return Err(invalid("the command is empty"));
            }
            let words: Vec<&str> = command.iter().map(String::as_str).collect();
            self.side(RUN, &words, None).await
        })
    }

    /// Asked of Mimir's own tmux server on the host, which keeps the
    /// sessions there. A host without tmux keeps none and cannot say.
    fn first_process<'a>(&'a self, session: &'a str) -> Answer<'a, Result<Option<u32>, HostError>> {
        Box::pin(async move {
            // The name goes into a tmux target: only a plain one may.
            check_session(session).map_err(|failure| invalid(failure.to_string()))?;
            match self.side(FIRST_PROCESS, &[session], None).await {
                // What tmux printed is data: a number, or no process.
                Ok(answer) => Ok(process_number(&answer)),
                Err(HostError::Failed(code)) if host_lacks(code) => {
                    Err(HostError::NotSupported("say what runs in a session"))
                }
                // tmux says no when the session or its server is not
                // there. `ssh` saying no is another matter.
                Err(HostError::Failed(code)) if code != SSH_FAILED => Ok(None),
                Err(other) => Err(other),
            }
        })
    }

    fn processes(&self) -> Answer<'_, Result<String, HostError>> {
        Box::pin(async move {
            // One byte more than is handed over, so that a listing that
            // is too long is seen and cut at a line.
            let most = Most::Start(MAX_LISTING_BYTES + 1);
            match self.side_within(PROCESSES, &[], None, most).await {
                Ok(listed) => Ok(listing(&listed)),
                Err(HostError::Failed(code)) if host_lacks(code) => {
                    Err(HostError::NotSupported("list its processes"))
                }
                Err(other) => Err(other),
            }
        })
    }

    /// What the system of the host says of the process. Whatever keeps it
    /// from saying it, the answer is that the host does not tell; only a
    /// connection that is not there is said as such.
    fn working_directory(&self, process: u32) -> Answer<'_, Result<Option<String>, HostError>> {
        Box::pin(async move {
            let number = process.to_string();
            // A path and the line break after it. A host that sends more
            // is not telling a directory.
            let most = Most::Whole(MAX_DIRECTORY_BYTES + 1);
            match self
                .side_within(WORKING_DIRECTORY, &[&number], None, most)
                .await
            {
                Ok(told) => Ok(told.strip_suffix(b"\n").and_then(directory_text)),
                Err(HostError::NotConnected) => Err(HostError::NotConnected),
                // The process is gone, it is another user's, or the host
                // has no such place to ask.
                Err(_) => Ok(None),
            }
        })
    }

    /// Read with a fixed script over the connection that stands; it takes
    /// no word of the caller and writes nothing. A host that sends more
    /// than an answer can be is refused as the side channel refuses it.
    fn load(&self) -> Answer<'_, Result<Option<mimir_proto::HostLoad>, HostError>> {
        Box::pin(async move {
            let most = Most::Whole(crate::host_load::MAX_LOAD_TOLD);
            let told = self
                .side_within(crate::host_load::LOAD_SCRIPT, &[], None, most)
                .await?;
            Ok(crate::host_load::load_in(&told))
        })
    }

    /// What the system of the host says of the shell and its children.
    /// Whatever keeps it from saying it is no: only a connection that is
    /// not there is said as such.
    fn shell_waits(&self, process: u32) -> Answer<'_, Result<Option<bool>, HostError>> {
        Box::pin(async move {
            let number = process.to_string();
            let most = Most::Whole(crate::host::MAX_SHELL_LISTING);
            match self.side_within(SHELL_WAITS, &[&number], None, most).await {
                Ok(told) => Ok(crate::host::shell_waits_in(&told)),
                Err(HostError::NotConnected) => Err(HostError::NotConnected),
                Err(_) => Ok(Some(false)),
            }
        })
    }

    /// Looked for among the processes of the login user on the host, with
    /// a fixed script that is given the mark as a word of its own. Whatever
    /// keeps the host from saying it is no shell: only a connection that is
    /// not there is said as such.
    fn marked_shell<'a>(
        &'a self,
        mark: &'a PaneMark,
    ) -> Answer<'a, Result<Option<u32>, HostError>> {
        Box::pin(async move {
            // Checked once more: only a mark of the one form goes to the
            // host.
            let Some(mark) = PaneMark::parse(mark.as_str()) else {
                return Ok(None);
            };
            let most = Most::Whole(MAX_MARKED_LISTING);
            match self
                .side_within(FIND_MARKED, &[mark.as_str()], None, most)
                .await
            {
                Ok(told) => Ok(marked_root_in(&told)),
                Err(HostError::NotConnected) => Err(HostError::NotConnected),
                Err(_) => Ok(None),
            }
        })
    }

    /// What `git` on the host says of the directory. Whatever keeps it
    /// from saying a remote (no Git, no repository, no such remote, an
    /// answer that is too long or too slow) is the answer that there is
    /// none; only a connection that is not there is said as such.
    fn remote_origin<'a>(
        &'a self,
        directory: &'a str,
    ) -> Answer<'a, Result<Option<String>, HostError>> {
        Box::pin(async move {
            let Some(directory) = directory_text(directory.as_bytes()) else {
                return Ok(None);
            };
            // A remote and the line break after it. A host that sends more
            // is not telling a remote.
            let most = Most::Whole(crate::forge::MAX_REMOTE_BYTES + 1);
            match self
                .side_within(REMOTE_ORIGIN, &[&directory], None, most)
                .await
            {
                Ok(told) => Ok(remote_text(&told)),
                Err(HostError::NotConnected) => Err(HostError::NotConnected),
                Err(_) => Ok(None),
            }
        })
    }

    /// What `git` on the host says of the directory, with a fixed script.
    /// Whatever keeps it from saying where the directory is (no Git, no
    /// repository, an answer that is too long, too slow or of another
    /// form) is the answer that it is nowhere; only a connection that is
    /// not there is said as such.
    fn git_head<'a>(
        &'a self,
        directory: &'a str,
    ) -> Answer<'a, Result<Option<mimir_proto::GitHead>, HostError>> {
        Box::pin(async move {
            let Some(directory) = directory_text(directory.as_bytes()) else {
                return Ok(None);
            };
            let most = Most::Whole(crate::git_head::MAX_HEAD_BYTES);
            match self.side_within(GIT_HEAD, &[&directory], None, most).await {
                Ok(told) => Ok(crate::git_head::head_in(&told)),
                Err(HostError::NotConnected) => Err(HostError::NotConnected),
                Err(_) => Ok(None),
            }
        })
    }

    /// What `git` on the host says is the top of the worktree of the
    /// directory, with a fixed script. As for the branch, whatever keeps
    /// it from saying is the answer that there is none; only a connection
    /// that is not there is said as such.
    fn git_top<'a>(&'a self, directory: &'a str) -> Answer<'a, Result<Option<String>, HostError>> {
        Box::pin(async move {
            let Some(directory) = directory_text(directory.as_bytes()) else {
                return Ok(None);
            };
            let most = Most::Whole(crate::git_head::MAX_TOP_BYTES);
            match self.side_within(GIT_TOP, &[&directory], None, most).await {
                Ok(told) => Ok(crate::git_head::top_in(&told)),
                Err(HostError::NotConnected) => Err(HostError::NotConnected),
                Err(_) => Ok(None),
            }
        })
    }

    fn list_files<'a>(
        &'a self,
        directory: &'a HomePath,
    ) -> Answer<'a, Result<Vec<FileInfo>, HostError>> {
        Box::pin(async move {
            // The names are words of their own for the script: none of
            // them is part of what a shell reads.
            let names: Vec<&str> = directory.names().iter().map(String::as_str).collect();
            let most = Most::Start(MAX_LISTING_BYTES + 1);
            match self.side_within(LIST_FILES, &names, None, most).await {
                Ok(listed) => Ok(listed_files(&listed)),
                Err(HostError::Failed(code)) if host_lacks(code) => {
                    Err(HostError::NotSupported("list files"))
                }
                Err(other) => Err(other),
            }
        })
    }

    fn read_file_end<'a>(
        &'a self,
        file: &'a HomePath,
        most: u64,
    ) -> Answer<'a, Result<Option<Vec<u8>>, HostError>> {
        Box::pin(async move {
            let most = most.min(MAX_FILE_END_BYTES);
            let count = most.to_string();
            let mut words = vec![count.as_str()];
            words.extend(file.names().iter().map(String::as_str));
            // Held to what was asked for here too, whatever the host
            // sends: a file may grow while it is read, and a host is not
            // taken at its word.
            let taken = Most::Start(usize::try_from(most).unwrap_or(usize::MAX));
            match self.side_within(READ_END, &words, None, taken).await {
                Ok(end) => Ok(Some(end)),
                Err(HostError::Failed(NOT_THERE)) => Ok(None),
                Err(HostError::Failed(code)) if host_lacks(code) => {
                    Err(HostError::NotSupported("read files"))
                }
                Err(other) => Err(other),
            }
        })
    }
}

/// Whether a script of Mimir's ended the way it does on a host that lacks
/// a program it needs: with its own code for that, or with the code of a
/// shell that did not find or could not start the program.
fn host_lacks(code: i32) -> bool {
    code == LACKING || NOT_STARTED.contains(&code)
}

/// The files of a directory as [`LIST_FILES`] printed them on a host. The
/// listing is data from a host: a line that is not of the form of the
/// script is left out, and so is a name that is not plain. At most
/// [`MAX_LISTED_FILES`], and of a listing that is too long only the lines
/// that arrived whole.
fn listed_files(listed: &[u8]) -> Vec<FileInfo> {
    let text = listing(listed);
    // Not `lines`: that takes a carriage return at the end of a line away,
    // and with it a part of a name.
    text.split('\n')
        .filter_map(listed_file)
        .take(MAX_LISTED_FILES)
        .collect()
}

/// One line of such a listing: the time of change in seconds, the size,
/// and the name between `./` and `/`.
fn listed_file(line: &str) -> Option<FileInfo> {
    let digits = |word: &str| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit());
    let mut parts = line.splitn(3, ' ');
    let (changed, size, name) = (parts.next()?, parts.next()?, parts.next()?);
    let seconds: u64 = match changed.strip_prefix('-') {
        // Before the epoch: as on this machine, the epoch.
        Some(before) if digits(before) => 0,
        _ if digits(changed) => changed.parse().ok()?,
        _ => return None,
    };
    if !digits(size) {
        return None;
    }
    let size: u64 = size.parse().ok()?;
    let name = name.strip_prefix("./")?.strip_suffix('/')?;
    plain_name(name).then(|| FileInfo {
        name: name.to_owned(),
        modified_ms: seconds.saturating_mul(1000),
        size,
    })
}

/// What `ssh` with these options makes of its configuration for `host`,
/// asked with `ssh -G`, which reads the configuration and connects to
/// nothing. `None` if it does not answer in time or not in full.
async fn configured_by(
    ssh: tokio::process::Command,
    options: Vec<OsString>,
    host: &str,
) -> Option<Configured> {
    read_configured(dump_by(ssh, options, host).await?.as_bytes())
}

/// What `ssh -G` prints with these options for this host, whole. It reads
/// the configuration and connects to nothing. `None` if it does not answer
/// in time, fails, or prints what is not text. `ssh` is made by
/// [`ssh_process`].
async fn dump_by(
    mut ssh: tokio::process::Command,
    options: Vec<OsString>,
    host: &str,
) -> Option<String> {
    ssh.args(options)
        .args(["-G", "--"])
        .arg(host)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let printed = timeout(CHECK_PATIENCE, spawn::output(&mut ssh))
        .await
        .ok()?
        .ok()?;
    if !printed.status.success() {
        return None;
    }
    String::from_utf8(printed.stdout).ok()
}

/// The options of a call of `ssh` without the configuration file of the
/// client (`-F` and its path), for a call that is given one of its own.
fn without_config(options: Vec<OsString>) -> Vec<OsString> {
    let mut kept = Vec::with_capacity(options.len());
    let mut words = options.into_iter();
    while let Some(word) = words.next() {
        if word == "-F" {
            words.next();
            continue;
        }
        kept.push(word);
    }
    kept
}

/// The paths the chosen key of a login is given to `ssh` with (`-i`), the
/// key file of the profile as `ssh` reads it (`~/` below the home).
fn chosen_paths(first: &[OsString], profile: &SshProfile, home: Option<&Path>) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = first
        .windows(2)
        .filter(|pair| pair[0] == "-i")
        .map(|pair| PathBuf::from(&pair[1]))
        .collect();
    if profile.auth == SshAuth::Key && !profile.key_path.is_empty() {
        match (profile.key_path.strip_prefix("~/"), home) {
            (Some(below), Some(home)) => paths.push(home.join(below)),
            _ => paths.push(PathBuf::from(&profile.key_path)),
        }
    }
    paths
}

/// Reads the whole lines of the log of a login out of `pending`; what
/// `ssh` would have written to the terminal comes back.
fn read_log_lines(pending: &mut Vec<u8>, reading: &mut LogReading) -> Vec<u8> {
    let mut said = Vec::new();
    while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
        let line: Vec<u8> = pending.drain(..=end).collect();
        let line = String::from_utf8_lossy(&line);
        if line.trim().is_empty() {
            continue;
        }
        if let Some(passed) = reading.line(&line) {
            said.extend_from_slice(passed.as_bytes());
        }
    }
    said
}

/// What a login with a chosen key needs where the user's own SSH settings
/// would offer other keys too (`crate::other_keys`).
#[derive(Default, Clone)]
pub(crate) struct KeysWay {
    /// The answer for this login: the one given in the pane this one time,
    /// or the one kept with the profile. `None`: the user is asked.
    pub(crate) answer: Option<OtherKeysAnswer>,
    /// The directory of the short-lived files of logins.
    pub(crate) runtime: Option<RuntimeDir>,
    /// The home of the user, for a key file under `~/`.
    pub(crate) home: Option<PathBuf>,
    /// Where it is written down which key got in.
    pub(crate) record: Option<Arc<AcceptedRecord>>,
    /// Where `ssh` hands over the host key it is sent
    /// (`crate::handed_key`), at any login.
    pub(crate) key_place: Option<KeyPlace>,
}

/// Writes down in the log of the logins which key got in where a login
/// with a chosen key went as the user's settings say: the fingerprint and
/// nothing else of the key, with the profile and the pane.
pub(crate) struct AcceptedRecord {
    pub(crate) log: Arc<crate::audit::AuditLog>,
    pub(crate) profile: String,
    pub(crate) pane: mimir_proto::PaneId,
}

impl AcceptedRecord {
    async fn accepted(&self, accepted: &AcceptedKey) {
        let (tool, fingerprint) = match accepted {
            AcceptedKey::Key { fingerprint, .. } => ("login_key_accepted", Some(fingerprint)),
            AcceptedKey::NoKey => ("login_without_key", None),
            AcceptedKey::NotKnown => ("login_key_not_known", None),
        };
        let entry = crate::audit::AuditEntry {
            time: crate::hook_server::now_ms(),
            role: crate::audit::LOGIN,
            client: crate::audit::LOGIN_CLIENT.to_owned(),
            tool,
            level: None,
            pane: Some(self.pane.0),
            profile: Some(self.profile.clone()),
            key: None,
            size: None,
            address: None,
            allowed_by: None,
            named: false,
            outcome: crate::audit::AuditOutcome::Done,
            local_port: None,
            remote_port: None,
            ssh_key: fingerprint.cloned(),
        };
        let log = Arc::clone(&self.log);
        let _ = tokio::task::spawn_blocking(move || {
            crate::audit::AuditSink::record(log.as_ref(), &entry)
        })
        .await;
    }
}

/// Why no connection can be named.
const NO_RANDOM: &str = "the system gives no random bytes for the name of the connection";

/// The random part of this run in the names the shared connections are
/// found by, kept in memory alone and the same for every host of the
/// process: a profile that is changed and changed back finds its connection
/// (`crate::retired_hosts`). `None` if the system gives no random bytes;
/// nothing predictable takes their place.
fn run_part() -> Option<&'static [u8; 32]> {
    static RUN: std::sync::OnceLock<Option<[u8; 32]>> = std::sync::OnceLock::new();
    RUN.get_or_init(random_part).as_ref()
}

/// Bytes nobody can know, from the system.
fn random_part() -> Option<[u8; 32]> {
    use std::io::Read as _;
    let mut bytes = [0_u8; 32];
    let mut random = std::fs::File::open("/dev/urandom").ok()?;
    random.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

/// What the names of the sockets of one way to a host are made from in one
/// run.
fn way_digest(run: &[u8; 32], way: &str) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::new()
        .chain_update(run)
        .chain_update(way.as_bytes())
        .finalize()
        .into()
}

/// How many bytes [`numbered`] has.
const NUMBERED_LENGTH: usize = 2 + 1 + 16;

/// The end of the name of the socket of one shared connection: its number in
/// two digits, a dash and sixteen digits that follow from the way and the
/// number.
fn numbered(how: &[u8; 32], carrier: usize) -> String {
    use sha2::{Digest, Sha256};
    let number = format!("{carrier:02}");
    let digest = Sha256::new()
        .chain_update(how)
        .chain_update(number.as_bytes())
        .finalize();
    let end: String = digest
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{number}-{end}")
}

fn invalid(message: impl Into<String>) -> HostError {
    HostError::Invalid(message.into())
}

/// Adds `-o name=value`.
fn option(options: &mut Vec<OsString>, name: &str, value: &str) {
    options.push("-o".into());
    options.push(format!("{name}={value}").into());
}

/// What the shell of a pane on a host starts with: a program that was
/// named as it was named; else the clean shell where the profile says so;
/// else the host's own start (`None`). Where the pane begins `isolated`,
/// the shell keeps its history in no file ([`before_shell`]): the clean
/// shell behind it, and the host's own start as the login shell behind it.
pub(crate) fn shell_program(
    command: Option<Vec<String>>,
    shell: SshShell,
    isolated: bool,
) -> Option<Vec<String>> {
    let quiet: &[&str] = before_shell(isolated);
    match (command, shell) {
        (Some(command), _) => Some(command),
        (None, SshShell::Clean) => {
            let words: Vec<&str> = quiet
                .iter()
                .copied()
                .chain(["/bin/sh", "-c", CLEAN_SHELL, "mimir"])
                .collect();
            Some(afresh(&words))
        }
        (None, _) if isolated => Some(
            quiet
                .iter()
                .copied()
                .chain(["/bin/sh", "-c", LOGIN_SHELL, "mimir"])
                .map(str::to_owned)
                .collect(),
        ),
        (None, _) => None,
    }
}

/// The bash with the user's own settings, started by `script` with `word`
/// in an environment made anew, and where the pane begins `isolated`
/// without a history file ([`before_shell`]). The bash that only starts it
/// reads no settings either: one that is run through `sshd` without a
/// terminal of its own would read `~/.bashrc` of the host otherwise.
fn own_program(script: &str, word: &str, isolated: bool) -> Vec<String> {
    let quiet: &[&str] = before_shell(isolated);
    let words: Vec<&str> = quiet
        .iter()
        .copied()
        .chain(["bash", "--noprofile", "--norc", "-c", script, "mimir", word])
        .collect();
    afresh(&words)
}

/// The words of a program, started with an environment made anew.
fn afresh(program: &[&str]) -> Vec<String> {
    ["/bin/sh", "-c", FRESH_ENVIRONMENT, "mimir"]
        .iter()
        .chain(program)
        .map(|word| (*word).to_owned())
        .collect()
}

/// Gives a shell started with [`OWN_SHELL`] the settings it waits for.
///
/// `ssh` is the number of the `ssh` that carries the terminal: as long as
/// its own terminal here still reads lines and shows what is typed, nothing
/// is sent, or the settings would be shown and cut. Whatever the host said
/// before the shell was ready goes on to the pane, and so does the end of a
/// session that never got that far.
async fn hand_over_settings(
    session: Session,
    ssh: Option<u32>,
    settings: &str,
) -> Result<Session, HostError> {
    let (backend, mut events) = session.into_parts();
    let mut said = Vec::new();
    let mut ended = None;
    let ready = async {
        loop {
            match events.recv().await {
                Some(PtyEvent::Output(bytes)) => {
                    said.extend_from_slice(&bytes);
                    let at = said
                        .windows(SETTINGS_READY.len())
                        .position(|window| window == SETTINGS_READY);
                    if let Some(at) = at {
                        said.drain(at..at + SETTINGS_READY.len());
                        break;
                    }
                    if said.len() > MAX_OUTPUT {
                        return Err(invalid("the host says too much before the shell starts"));
                    }
                }
                other => {
                    ended = other;
                    return Ok(false);
                }
            }
        }
        while ssh.is_some_and(crate::host::terminal_reads_lines) {
            tokio::time::sleep(SETTINGS_PAUSE).await;
        }
        Ok(true)
    };
    let ready = timeout(SIDE_PATIENCE, ready).await.map_err(|_| {
        HostError::Spawn("the host did not take the shell settings in time".to_owned())
    })??;
    if ready {
        backend
            .try_write(settings.as_bytes().to_vec())
            .map_err(|failure| HostError::Spawn(failure.to_string()))?;
    }
    let (forward, forwarded) = mpsc::channel(64);
    tokio::spawn(async move {
        if !said.is_empty() && forward.send(PtyEvent::Output(said)).await.is_err() {
            return;
        }
        if let Some(ended) = ended {
            let _ = forward.send(ended).await;
            return;
        }
        while let Some(event) = events.recv().await {
            if forward.send(event).await.is_err() {
                break;
            }
        }
    });
    Ok(Session::new(backend, forwarded))
}

/// What the name or the address of a host is written with.
fn host_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"._:%-".contains(&byte)
}

/// What the name of a user is written with.
fn user_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"._@+\\-".contains(&byte)
}

/// The program that carries a connection through a jump host: an `ssh` of
/// its own to the jump host that hands the bytes on to the target (`-W`).
/// It is started like the one to the target: with Mimir's files, with the
/// login the profile names for the jump host, and with nothing of an
/// agent where the agent is off. It asks its own questions in the
/// terminal, and it checks the host key of the jump host by itself.
///
/// `ssh` replaces `%` tokens in this line and then hands it to the user's
/// shell, whichever that is: every word is quoted for both.
fn jump_command(
    profile: &SshProfile,
    jump: &SshJump,
    client: &SshClient,
) -> Result<String, HostError> {
    let words = jump_words(profile, jump, client)?;
    let mut line = String::new();
    for word in &words {
        line.push_str(&proxy_word(word)?);
        line.push(' ');
    }
    // The target, as `ssh` fills it in: the only tokens of the line.
    line.push_str("'-W' '[%h]:%p' '--' ");
    line.push_str(&proxy_word(&jump.host)?);
    Ok(line)
}

/// The words of the program for the jump host before what it is to do: the
/// program, then its options. [`jump_command`] makes its line of them, and
/// the password helper asks `ssh -G` with them what `ssh` will make of the
/// jump host (`SshHost::login_hops`).
fn jump_words(
    profile: &SshProfile,
    jump: &SshJump,
    client: &SshClient,
) -> Result<Vec<String>, HostError> {
    jump_words_with(profile, jump, client, users_agent())
}

/// The socket of the user's own SSH agent, as `SSH_AUTH_SOCK` named it when
/// Mimir first asked (at the first host it made): never one of Mimir's own
/// agents, which only ever go to an `ssh` as `-o IdentityAgent=`.
fn users_agent() -> Option<&'static Path> {
    static AGENT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    AGENT
        .get_or_init(|| std::env::var_os("SSH_AUTH_SOCK").map(PathBuf::from))
        .as_deref()
}

/// The agent the `ssh` to a jump host may ask, as its `IdentityAgent`: the
/// user's own (`users_agent`) where the client may use an agent and its
/// path is one `ssh` takes as it is, `none` otherwise.
///
/// Always named (`docs/SPEC.md`, "Jump Host und Agenten", finding V4): the
/// `ssh` to the jump host is started by the `ssh` of the login as its
/// `ProxyCommand`, with that one's environment, and `ssh` puts the value of
/// its own `IdentityAgent` into `SSH_AUTH_SOCK` before it starts it. For a
/// login with a key of Mimir's that is Mimir's agent for this login, and
/// the `ssh` to the jump host descends from the `ssh` of the login, so the
/// agent would answer it: the jump host would get the key and signatures
/// that are the target's alone.
fn jump_agent(client: &SshClient, users: Option<&Path>) -> String {
    match users {
        Some(path) if client.agent && crate::ssh_keys::is_safe_for_ssh(path) => {
            path.to_str().unwrap_or("none").to_owned()
        }
        _ => "none".to_owned(),
    }
}

/// [`jump_words`] with the user's own agent given.
fn jump_words_with(
    profile: &SshProfile,
    jump: &SshJump,
    client: &SshClient,
    users: Option<&Path>,
) -> Result<Vec<String>, HostError> {
    check_word("jump host", &jump.host, 253, host_byte)?;
    // Without a user of its own the jump host is asked as the target's.
    let user = if jump.user.is_empty() {
        &profile.user
    } else {
        &jump.user
    };
    check_word("user of the jump host", user, 128, user_byte)?;
    if jump.port == 0 {
        return Err(invalid("the port of the jump host is zero"));
    }
    let program = client
        .program
        .to_str()
        .ok_or_else(|| invalid("the name of ssh is not text"))?;
    let mut words = vec![program.to_owned()];
    if let Some(config) = &client.config {
        words.extend(["-F".to_owned(), option_path(config)?]);
    }
    let mut set = |name: &str, value: &str| {
        words.extend(["-o".to_owned(), format!("{name}={value}")]);
    };
    // The way to the jump host is this program's alone: it shares none
    // and offers none.
    set("ControlMaster", "no");
    set("ControlPath", "none");
    set("ConnectTimeout", CONNECT_TIMEOUT);
    set("ServerAliveInterval", ALIVE_INTERVAL);
    set("ServerAliveCountMax", ALIVE_COUNT);
    if let Some(known_hosts) = &client.known_hosts {
        set("UserKnownHostsFile", &option_path(known_hosts)?);
    }
    if let Some(global) = client.global_known_hosts()? {
        set("GlobalKnownHostsFile", &global);
    }
    // Never the agent of the login it is started by, and nothing is
    // forwarded to the jump host ([`jump_agent`]).
    set("IdentityAgent", &jump_agent(client, users));
    set("ForwardAgent", "no");
    match jump.auth {
        SshAuth::Key => {
            let path = &jump.key_path;
            // `ssh` reads `%` in the path of a key as a token of its own,
            // on top of the one it reads in this line.
            if path.is_empty() || path.len() > 1024 || path.starts_with('-') || path.contains('%') {
                return Err(invalid(
                    "the path of the jump host's key is empty or not a path",
                ));
            }
            set("IdentitiesOnly", "yes");
            words.extend(["-i".to_owned(), path.clone()]);
        }
        SshAuth::Password => {
            set("PreferredAuthentications", "password,keyboard-interactive");
            set("PubkeyAuthentication", "no");
        }
        SshAuth::Agent => {}
    }
    words.extend([
        "-p".to_owned(),
        jump.port.to_string(),
        "-l".to_owned(),
        user.clone(),
    ]);
    Ok(words)
}

/// What `ssh` makes of its configuration for a host, as `ssh -G` says it:
/// the name it writes into its questions, and whether it checks host keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Configured {
    /// `hostname`: the host after `HostName` of the configuration.
    pub(crate) hostname: String,
    /// `hostkeyalias`, if one is set: `ssh` names the host so then.
    pub(crate) alias: Option<String>,
    /// What keeps the host key from being really checked, if anything
    /// does ([`weakness_in`]): then no stored secret is given for the host.
    pub(crate) weakened: Option<HostKeyWeakness>,
}

/// Who may get a stored secret at a login ([`SshHost::login_hops`]), and
/// why a secret was withheld from a hop, if one was.
#[derive(Debug, Default)]
pub(crate) struct LoginHops {
    pub(crate) hops: Vec<Hop>,
    /// The first hop whose secret was withheld because its host key is not
    /// really checked, as the pane says it.
    pub(crate) withheld: Option<ConnectFailure>,
}

impl LoginHops {
    /// What `ssh -G` said for a hop, if its host key is really checked;
    /// otherwise `None`, and the reason is noted for the pane.
    fn checked(&mut self, configured: Option<Configured>, jump: bool) -> Option<Configured> {
        let weakness = match &configured {
            None => Some(HostKeyWeakness::SettingsUnread),
            Some(found) => found.weakened,
        };
        match weakness {
            None => configured,
            Some(weakness) => {
                if self.withheld.is_none() {
                    self.withheld = Some(ConnectFailure::SecretWithheld { jump, weakness });
                }
                None
            }
        }
    }
}

/// Reads what `ssh -G` printed. `None` if it does not say the host name
/// and whether host keys are checked: then nothing is known.
pub(crate) fn read_configured(printed: &[u8]) -> Option<Configured> {
    let text = std::str::from_utf8(printed).ok()?;
    let (mut hostname, mut alias, mut checking) = (None, None, false);
    for line in text.lines() {
        let Some((key, value)) = line.split_once(' ') else {
            continue;
        };
        let value = value.trim();
        match key {
            "hostname" if !value.is_empty() => hostname = Some(value.to_owned()),
            "hostkeyalias" if !value.is_empty() => alias = Some(value.to_owned()),
            "stricthostkeychecking" => checking = true,
            _ => {}
        }
    }
    if !checking {
        return None;
    }
    Some(Configured {
        hostname: hostname?,
        alias,
        weakened: weakness_in(text),
    })
}

/// What in the dump of `ssh -G` keeps the host key from being really
/// checked (`docs/SPEC.md`, "Gespeichertes Passwort oder Passphrase",
/// "Host-Schlüssel"), the first in the order of [`HostKeyWeakness`]:
///
/// - `stricthostkeychecking` `false` (also written `no`, `off`): a changed
///   or unknown key does not stop the connection; `accept-new`: the key of
///   an unknown host is taken without asking. Not there at all: nothing is
///   known ([`HostKeyWeakness::SettingsUnread`]).
/// - `nohostauthenticationforlocalhost yes`: a host at a local address is
///   not checked at all, whichever host that is behind a forward.
/// - `verifyhostkeydns yes`: a key DNS vouches for is taken without asking;
///   whoever answers DNS decides.
/// - `userknownhostsfile` and `globalknownhostsfile` name nothing but
///   `/dev/null` and `none`: there is no known key to compare with.
/// - `knownhostscommand`: a program says which keys are known.
/// - `gssapikeyexchange yes` (Debian's OpenSSH): Kerberos may stand in for
///   the host key.
///
/// Not counted, because the key of this connection is still compared with
/// the known ones: `checkhostip` (only the address is not compared as
/// well), `hostkeyalias` (another name is looked up, and its key compared),
/// `updatehostkeys` (keys are added only after the host proved the known
/// one), `hostkeyalgorithms`, `revokedhostkeys` and certificate
/// authorities in a known file (the user's own trust).
pub(crate) fn weakness_in(dump: &str) -> Option<HostKeyWeakness> {
    let mut found: Vec<HostKeyWeakness> = Vec::new();
    let (mut checking, mut user_files, mut global_files) = (None, None, None);
    for line in dump.lines() {
        let Some((key, value)) = line.split_once(' ') else {
            continue;
        };
        let value = value.trim();
        let yes = matches!(value, "yes" | "true");
        match key {
            "stricthostkeychecking" => checking = Some(value.to_owned()),
            "nohostauthenticationforlocalhost" if yes => {
                found.push(HostKeyWeakness::LocalhostUnchecked);
            }
            "verifyhostkeydns" if yes => found.push(HostKeyWeakness::DnsTrusted),
            "knownhostscommand" if !value.is_empty() && value != "none" => {
                found.push(HostKeyWeakness::KnownHostsCommand);
            }
            "gssapikeyexchange" if yes => found.push(HostKeyWeakness::GssapiKeyExchange),
            "userknownhostsfile" => user_files = Some(value.to_owned()),
            "globalknownhostsfile" => global_files = Some(value.to_owned()),
            _ => {}
        }
    }
    match checking.as_deref() {
        None => found.push(HostKeyWeakness::SettingsUnread),
        Some("false" | "no" | "off") => found.push(HostKeyWeakness::StrictOff),
        Some("accept-new") => found.push(HostKeyWeakness::AcceptNew),
        Some(_) => {}
    }
    let nothing = |files: &str| {
        files
            .split_ascii_whitespace()
            .all(|file| matches!(file, "/dev/null" | "none"))
    };
    if let (Some(user), Some(global)) = (&user_files, &global_files) {
        if nothing(user) && nothing(global) {
            found.push(HostKeyWeakness::NoKnownHosts);
        }
    }
    found.into_iter().min_by_key(|weakness| *weakness as u8)
}

/// The names `ssh` may write for a host in its question: the alias of its
/// host key if one is set, otherwise the host name it resolved and the
/// name in the profile. In small letters.
fn names_in_question(configured: &Configured, in_profile: &str) -> Vec<String> {
    let mut names = match &configured.alias {
        Some(alias) => vec![alias.to_ascii_lowercase()],
        None => vec![
            configured.hostname.to_ascii_lowercase(),
            in_profile.to_ascii_lowercase(),
        ],
    };
    names.dedup();
    names
}

/// What `ssh` asks for when it logs in this way: a password, or the
/// passphrase of the key at this path (`~/` is the home of the user).
/// `None` for the agent: its keys have no passphrase to ask for.
fn asks_of(auth: SshAuth, key_path: &str, home: Option<&Path>) -> Option<Asks> {
    match auth {
        SshAuth::Password => Some(Asks::Password),
        SshAuth::Key => {
            let key = match key_path.strip_prefix("~/") {
                Some(below) => home?.join(below).to_str()?.to_owned(),
                None => key_path.to_owned(),
            };
            Some(Asks::Passphrase { key })
        }
        SshAuth::Agent => None,
    }
}

/// A word of the program for the jump host. It stands in single quotes,
/// and a `%` is doubled so that `ssh` leaves it alone. A word with a
/// character that some shell reads even inside single quotes is refused:
/// a quote, an exclamation mark, a control character, and a backslash
/// where it could take the next character or the closing quote with it.
fn proxy_word(word: &str) -> Result<String, HostError> {
    let read_anyway = |character: char| character.is_control() || "'!".contains(character);
    if word.is_empty()
        || word.chars().any(read_anyway)
        || word.contains("\\\\")
        || word.ends_with('\\')
    {
        return Err(invalid(
            "a value for the jump host has a quote, an exclamation mark, a control \
             character or a backslash that a shell could read as something else",
        ));
    }
    Ok(format!("'{}'", word.replace('%', "%%")))
}

/// A host or a user: not empty, not too long, only the characters that are
/// allowed there, and nothing `ssh` could read as an option.
fn check_word(
    what: &str,
    word: &str,
    longest: usize,
    allowed: impl Fn(u8) -> bool,
) -> Result<(), HostError> {
    if word.is_empty() {
        return Err(invalid(format!("the {what} is empty")));
    }
    if word.len() > longest || word.starts_with('-') || !word.bytes().all(allowed) {
        return Err(invalid(format!("the {what} is not a name of a {what}")));
    }
    Ok(())
}

/// A path as the value of an option of `ssh`, which takes such a value
/// apart at blanks and quotes and replaces `%` tokens in it. A path with
/// one of those is refused.
fn option_path(path: &Path) -> Result<String, HostError> {
    let text = path
        .to_str()
        .ok_or_else(|| invalid("a path for ssh is not text"))?;
    let taken_apart = |character: char| {
        character.is_whitespace() || character.is_control() || "\"'\\%".contains(character)
    };
    if text.is_empty() || text.chars().any(taken_apart) {
        return Err(invalid(
            "a path for ssh has a blank, a quote, a backslash or a percent sign",
        ));
    }
    Ok(text.to_owned())
}

/// The command line for the shell of the host: `/bin/sh` runs `script`
/// with `arguments`. Every word is quoted, so that the user's login shell,
/// whichever it is, hands it on unchanged.
pub(crate) fn remote_command(script: &str, arguments: &[&str]) -> Result<String, HostError> {
    let mut line = String::from("exec /bin/sh -c ");
    // Mimir's tmux server on the host is that of this instance.
    let script = script.replace("@SERVER@", &crate::instance::current().tmux_server());
    line.push_str(&quoted(&script)?);
    // The name of the script, for its messages.
    line.push_str(" mimir");
    for argument in arguments {
        line.push(' ');
        line.push_str(&quoted(argument)?);
    }
    Ok(line)
}

/// A word in single quotes for a shell.
pub(crate) fn quoted(word: &str) -> Result<String, HostError> {
    if word.contains('\0') {
        return Err(invalid("a word for the host has a NUL character"));
    }
    Ok(format!("'{}'", word.replace('\'', r"'\''")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell_history::NO_HISTORY;

    /// Every process this module starts is made in one of these places,
    /// which give an `ssh` the environment its client allows
    /// ([`ssh_process`]). A new `Command::new` elsewhere fails here, so that
    /// no `ssh` can again start with the user's agent in `SSH_AUTH_SOCK`
    /// where the client may not ask it.
    #[test]
    fn every_process_of_this_module_is_started_through_the_helpers() {
        let source = include_str!("ssh.rs");
        let code = &source[..source.find("#[cfg(test)]\nmod tests").expect("the tests")];
        let mut made: Vec<&str> = code
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with("//") && line.contains("Command::new("))
            .collect();
        made.sort_unstable();
        assert_eq!(
            made,
            [
                "PtyCommand::new(\"/bin/sh\")",
                "PtyCommand::new(&self.client.program)",
                "let mut ssh = std::process::Command::new(&self.program);",
                "let mut ssh = tokio::process::Command::new(program);",
                "let mut tmux = TmuxCommand::new(session, Arc::clone(&self.gate))",
            ]
        );
        // Both terminal starts go through the helper before anything else.
        assert!(code.contains("let start = self.client.terminal_process(start);"));
        assert!(code.contains(".transport_withholds(self.client.withheld());"));
    }

    /// Finding N11 of the fourth review: the probe of the deadline runs the
    /// `timeout` the shell around the checker runs, from the same places and
    /// with the same bounds, and only the word `refused` counts as failing.
    #[test]
    fn the_probe_of_the_deadline_runs_the_timeout_of_the_shell_as_it_does() {
        let shell = crate::guard::CHECK_SHELL;
        let places = "T=/usr/bin/timeout; [ -x \"$T\" ] || T=/bin/timeout; if [ -x \"$T\" ]; then ";
        // Behind the word that takes functions of the environment away.
        assert!(shell.starts_with(&format!("unset -f printf [ 2>/dev/null; {places}")));
        assert!(HOOK_DEADLINE.starts_with(places));
        let bounds = format!(
            "\"$T\" -k {} {} ",
            crate::guard::CHECK_KILL_AFTER_SECONDS,
            crate::guard::CHECK_DEADLINE_SECONDS
        );
        assert!(shell.contains(&bounds));
        assert!(HOOK_DEADLINE.contains(&format!("{bounds}true ")));
        assert!(deadline_refused(b"refused\n"));
        for told in [
            &b"works\n"[..],
            b"missing\n",
            b"",
            b"refused",
            b"refused\nworks\n",
        ] {
            assert!(!deadline_refused(told), "{told:?}");
        }
        // On this machine (coreutils) it works; a `timeout` that does not
        // take `-k` is what it finds out, without one it says so.
        let output = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(HOOK_DEADLINE)
            .output()
            .unwrap();
        assert!(output.status.success());
        let told = String::from_utf8(output.stdout).unwrap();
        let has_timeout = ["/usr/bin/timeout", "/bin/timeout"]
            .iter()
            .any(|place| Path::new(place).exists());
        assert_eq!(told, if has_timeout { "works\n" } else { "missing\n" });
    }

    #[test]
    fn an_ssh_without_the_agent_gets_none_of_its_variables() {
        let client = SshClient {
            agent: false,
            ..SshClient::for_user(PathBuf::from("/nonexistent"))
        };
        let removed: Vec<_> = client
            .blocking_process()
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| name.to_owned())
            .collect();
        assert_eq!(removed, ["SSH_AGENT_PID", "SSH_AUTH_SOCK"]);
        let allowed = SshClient::for_user(PathBuf::from("/nonexistent"));
        assert_eq!(allowed.blocking_process().get_envs().count(), 0);
        assert!(allowed.withheld().is_empty());
        assert_eq!(client.withheld(), AGENT_VARIABLES);
    }

    // What the password helper learns from `ssh -G` (`crate::askpass`).

    #[test]
    fn what_ssh_g_says_of_a_host_is_read_for_its_name_alias_and_host_key_checks() {
        let printed = b"user dev\nhostname build.example\nport 22\nstricthostkeychecking ask\n";
        assert_eq!(
            read_configured(printed),
            Some(Configured {
                hostname: "build.example".to_owned(),
                alias: None,
                weakened: None,
            })
        );
        let aliased = b"hostname 10.0.0.5\nhostkeyalias build\nstricthostkeychecking true\n";
        let configured = read_configured(aliased).expect("read");
        assert_eq!(configured.alias.as_deref(), Some("build"));
        // ssh names the host by its alias then, and by nothing else.
        assert_eq!(names_in_question(&configured, "Build.Example"), ["build"]);
        let plain = read_configured(printed).unwrap();
        assert_eq!(
            names_in_question(&plain, "Build.Example"),
            ["build.example"]
        );
        let other = read_configured(b"hostname 10.0.0.5\nstricthostkeychecking ask\n").unwrap();
        assert_eq!(
            names_in_question(&other, "Build.Example"),
            ["10.0.0.5", "build.example"]
        );
        // Host keys not checked: a changed key would not stop the login.
        for off in ["false", "no", "off"] {
            let printed = format!("hostname h\nstricthostkeychecking {off}\n");
            assert_eq!(
                read_configured(printed.as_bytes()).unwrap().weakened,
                Some(HostKeyWeakness::StrictOff),
                "{off}"
            );
        }
        // Since 22 December 2026 (finding M6) `accept-new` withholds too:
        // the key of a host that is not known yet is taken unasked.
        assert_eq!(
            read_configured(b"hostname h\nstricthostkeychecking accept-new\n")
                .unwrap()
                .weakened,
            Some(HostKeyWeakness::AcceptNew)
        );
        for on in ["true", "yes", "ask"] {
            let printed = format!("hostname h\nstricthostkeychecking {on}\n");
            assert_eq!(
                read_configured(printed.as_bytes()).unwrap().weakened,
                None,
                "{on}"
            );
        }
        // What does not say both is nothing known.
        assert_eq!(read_configured(b"hostname h\n"), None);
        assert_eq!(read_configured(b"stricthostkeychecking ask\n"), None);
        assert_eq!(read_configured(b"\xff\xfe"), None);
        assert_eq!(read_configured(b""), None);
    }

    /// A dump of `ssh -G` as OpenSSH 9 prints it for a host whose key is
    /// checked, with `changed` in the place of the line of the same key.
    fn dump_with(changed: &[&str]) -> String {
        let normal = [
            "hostname h.example",
            "stricthostkeychecking ask",
            "nohostauthenticationforlocalhost no",
            "verifyhostkeydns false",
            "checkhostip no",
            "userknownhostsfile ~/.ssh/known_hosts ~/.ssh/known_hosts2",
            "globalknownhostsfile /etc/ssh/ssh_known_hosts /etc/ssh/ssh_known_hosts2",
            "updatehostkeys true",
            "gssapikeyexchange no",
        ];
        let mut lines: Vec<String> = Vec::new();
        for line in normal {
            let key = line.split(' ').next().unwrap();
            match changed
                .iter()
                .find(|new| new.split(' ').next() == Some(key))
            {
                Some(new) => lines.push((*new).to_owned()),
                None => lines.push(line.to_owned()),
            }
        }
        // A line of a key the normal dump does not have.
        for new in changed {
            let key = new.split(' ').next().unwrap();
            if !normal
                .iter()
                .any(|line| line.split(' ').next() == Some(key))
            {
                lines.push((*new).to_owned());
            }
        }
        lines.join("\n") + "\n"
    }

    #[test]
    fn a_stored_secret_is_withheld_wherever_the_host_key_is_not_really_checked() {
        use mimir_proto::ssh::HostKeyWeakness::*;
        let table: [(&[&str], Option<HostKeyWeakness>); 22] = [
            (&[], None),
            (&["stricthostkeychecking true"], None),
            (&["stricthostkeychecking false"], Some(StrictOff)),
            (&["stricthostkeychecking no"], Some(StrictOff)),
            (&["stricthostkeychecking off"], Some(StrictOff)),
            (&["stricthostkeychecking accept-new"], Some(AcceptNew)),
            (
                &["nohostauthenticationforlocalhost yes"],
                Some(LocalhostUnchecked),
            ),
            (&["verifyhostkeydns yes"], Some(DnsTrusted)),
            (&["verifyhostkeydns true"], Some(DnsTrusted)),
            // `ask` shows what DNS says and still asks the user.
            (&["verifyhostkeydns ask"], None),
            (
                &[
                    "userknownhostsfile /dev/null",
                    "globalknownhostsfile /dev/null",
                ],
                Some(NoKnownHosts),
            ),
            (
                &[
                    "userknownhostsfile none",
                    "globalknownhostsfile /dev/null none",
                ],
                Some(NoKnownHosts),
            ),
            // One real file is enough to compare with.
            (&["userknownhostsfile /dev/null"], None),
            (
                &[
                    "userknownhostsfile /dev/null",
                    "globalknownhostsfile /dev/null /etc/ssh/ssh_known_hosts",
                ],
                None,
            ),
            (
                &["knownhostscommand /usr/local/bin/keys %H"],
                Some(KnownHostsCommand),
            ),
            (&["knownhostscommand none"], None),
            (&["gssapikeyexchange yes"], Some(GssapiKeyExchange)),
            // Not counted: the key is still compared with the known ones.
            (&["checkhostip yes"], None),
            (&["hostkeyalias build"], None),
            (&["updatehostkeys ask"], None),
            // Several: the first in the order of the kind.
            (
                &["verifyhostkeydns yes", "stricthostkeychecking no"],
                Some(StrictOff),
            ),
            (
                &["gssapikeyexchange yes", "stricthostkeychecking accept-new"],
                Some(AcceptNew),
            ),
        ];
        for (changed, expected) in table {
            let dump = dump_with(changed);
            let configured = read_configured(dump.as_bytes()).expect("read");
            assert_eq!(configured.weakened, expected, "{changed:?}");
            assert_eq!(weakness_in(&dump), expected, "{changed:?}");
        }
        // Without the line of host key checking nothing is known.
        assert_eq!(
            weakness_in("hostname h\nuserknownhostsfile ~/.ssh/known_hosts\n"),
            Some(SettingsUnread)
        );
    }

    #[test]
    fn a_hop_whose_host_key_is_not_really_checked_gets_nothing_and_the_pane_says_why() {
        let mut found = LoginHops::default();
        let checked = read_configured(dump_with(&[]).as_bytes());
        assert!(found.checked(checked, false).is_some());
        assert_eq!(found.withheld, None);
        let weak = read_configured(dump_with(&["stricthostkeychecking accept-new"]).as_bytes());
        assert!(found.checked(weak, true).is_none());
        assert_eq!(
            found.withheld,
            Some(ConnectFailure::SecretWithheld {
                jump: true,
                weakness: HostKeyWeakness::AcceptNew,
            })
        );
        // `ssh -G` that did not answer: nothing, and said as such; the
        // first reason stays.
        assert!(found.checked(None, false).is_none());
        assert!(matches!(
            found.withheld,
            Some(ConnectFailure::SecretWithheld { jump: true, .. })
        ));
        let mut unread = LoginHops::default();
        assert!(unread.checked(None, false).is_none());
        assert_eq!(
            unread.withheld,
            Some(ConnectFailure::SecretWithheld {
                jump: false,
                weakness: HostKeyWeakness::SettingsUnread,
            })
        );
    }

    #[test]
    fn what_ssh_asks_for_follows_the_way_of_logging_in() {
        let home = Path::new("/home/dev");
        assert_eq!(
            asks_of(SshAuth::Password, "", Some(home)),
            Some(Asks::Password)
        );
        assert_eq!(
            asks_of(SshAuth::Key, "/keys/id_ed25519", Some(home)),
            Some(Asks::Passphrase {
                key: "/keys/id_ed25519".to_owned()
            })
        );
        assert_eq!(
            asks_of(SshAuth::Key, "~/.ssh/id_ed25519", Some(home)),
            Some(Asks::Passphrase {
                key: "/home/dev/.ssh/id_ed25519".to_owned()
            })
        );
        // Without a home a path below it is not known.
        assert_eq!(asks_of(SshAuth::Key, "~/.ssh/id_ed25519", None), None);
        // The agent holds its keys; there is nothing to ask for.
        assert_eq!(asks_of(SshAuth::Agent, "", Some(home)), None);
    }

    #[test]
    fn the_words_for_the_jump_host_are_those_of_its_proxy_command() {
        let host = behind_a_jump_host(SshJump {
            host: "jump.invalid".to_owned(),
            port: 2222,
            user: "gate".to_owned(),
            auth: SshAuth::Password,
            key_path: String::new(),
        });
        let words = host.jump_words.clone().expect("words");
        let line = host.jump.clone().expect("a line");
        assert_eq!(words.first().map(String::as_str), Some("ssh"));
        for word in &words {
            assert!(line.contains(&proxy_word(word).unwrap()), "{word}");
        }
        assert!(!words.iter().any(|word| word == "-W"));
        assert!(words.ends_with(&["-l".to_owned(), "gate".to_owned()]));
    }

    fn behind_a_jump_host(jump: SshJump) -> SshHost {
        let profile = SshProfile {
            id: "0123456789abcdef0123456789abcdef".to_owned(),
            host: "target.invalid".to_owned(),
            user: "dev".to_owned(),
            jump: Some(jump),
            ..SshProfile::default()
        };
        let client = SshClient {
            program: "ssh".into(),
            config: Some("/dev/null".into()),
            known_hosts: Some("/k/known_hosts".into()),
            own_known_hosts: None,
            agent: false,
            control_directory: "/nonexistent/control".into(),
        };
        SshHost::new(profile, client).expect("a good profile")
    }

    #[test]
    fn the_way_through_a_jump_host_is_one_program_with_every_word_quoted() {
        let host = behind_a_jump_host(SshJump {
            // An address with a zone: its `%` is not a token of `ssh`.
            host: "fe80::1%eth0".to_owned(),
            port: 2222,
            user: String::new(),
            auth: SshAuth::Key,
            key_path: "~/keys/my key".to_owned(),
        });
        assert_eq!(
            host.jump.as_deref(),
            Some(
                "'ssh' '-F' '/dev/null' '-o' 'ControlMaster=no' '-o' 'ControlPath=none' \
                 '-o' 'ConnectTimeout=10' '-o' 'ServerAliveInterval=15' \
                 '-o' 'ServerAliveCountMax=2' '-o' 'UserKnownHostsFile=/k/known_hosts' \
                 '-o' 'GlobalKnownHostsFile=/dev/null' '-o' 'IdentityAgent=none' \
                 '-o' 'ForwardAgent=no' \
                 '-o' 'IdentitiesOnly=yes' '-i' '~/keys/my key' '-p' '2222' '-l' 'dev' \
                 '-W' '[%h]:%p' '--' 'fe80::1%%eth0'"
            )
        );
        // The way is known only to a call that may make the connection.
        let making = host.making();
        assert!(making
            .iter()
            .any(|word| word.to_string_lossy().starts_with("ProxyCommand='ssh' ")));
        assert!(!host
            .options_on(NO_CONNECTION)
            .iter()
            .any(|word| word.to_string_lossy().contains("ProxyCommand")));
    }

    /// Whether these options let `ssh` make a connection or log in by
    /// itself: anything but `ControlMaster=no`, a way to the host other
    /// than the program that fails, a connection that stays, a question,
    /// a jump host, or a key file of its own.
    fn could_log_in(options: &[OsString]) -> Vec<String> {
        let words: Vec<String> = options
            .iter()
            .map(|word| word.to_string_lossy().into_owned())
            .collect();
        let mut found = Vec::new();
        for (at, word) in words.iter().enumerate() {
            let value = |name: &str| {
                word.strip_prefix(name)
                    .and_then(|rest| rest.strip_prefix('='))
                    .map(str::to_owned)
            };
            if value("ControlMaster").is_some_and(|value| value != "no")
                || value("ProxyCommand").is_some_and(|value| value != "false")
                || value("BatchMode").is_some_and(|value| value != "yes")
                || value("ControlPersist").is_some()
                || value("ProxyJump").is_some()
                || ["-i", "-J", "-M", "-S"].contains(&word.as_str())
                    && words
                        .get(at.wrapping_sub(1))
                        .is_none_or(|before| before != "-o")
            {
                found.push(word.clone());
            }
        }
        found
    }

    /// Hosts of every way to log in, with and without a jump host.
    fn every_kind_of_host() -> Vec<SshHost> {
        let jump = SshJump {
            host: "jump.invalid".to_owned(),
            port: 22,
            user: String::new(),
            auth: SshAuth::Key,
            key_path: "/keys/jump".to_owned(),
        };
        let mut hosts = Vec::new();
        for (auth, key_path) in [
            (SshAuth::Key, "/keys/id_ed25519"),
            (SshAuth::Password, ""),
            (SshAuth::Agent, ""),
        ] {
            for jump in [None, Some(jump.clone())] {
                for login in [
                    SshLogin::Configured,
                    SshLogin::VaultKey {
                        key: "k".to_owned(),
                        ignore_forward_agent: false,
                    },
                ] {
                    let profile = SshProfile {
                        id: "0123456789abcdef0123456789abcdef".to_owned(),
                        host: "target.invalid".to_owned(),
                        user: "dev".to_owned(),
                        auth,
                        key_path: key_path.to_owned(),
                        jump: jump.clone(),
                        login,
                        ..SshProfile::default()
                    };
                    let client = SshClient {
                        program: "ssh".into(),
                        config: Some("/dev/null".into()),
                        known_hosts: Some("/k/known_hosts".into()),
                        own_known_hosts: None,
                        agent: true,
                        control_directory: "/nonexistent/control".into(),
                    };
                    hosts.push(SshHost::new(profile, client).expect("a good profile"));
                }
            }
        }
        hosts
    }

    #[test]
    fn every_call_that_rides_on_the_shared_connection_cannot_log_in_by_itself() {
        for host in every_kind_of_host() {
            for carrier in [0, 1, 7] {
                let riding = host.riding(carrier);
                let words: Vec<String> = riding
                    .iter()
                    .map(|word| word.to_string_lossy().into_owned())
                    .collect();
                // The three come first: `ssh` takes the first value of an
                // option, so nothing after them can change them.
                assert_eq!(&words[..6], &RIDING[..], "{words:?}");
                assert_eq!(could_log_in(&riding), Vec::<String>::new(), "{words:?}");
                // No connection of this run, so no way to any (finding
                // R11 of the seventh review): the path of a socket here
                // would be used without a proof of who made it.
                let path = format!("ControlPath={NO_CONNECTION}");
                assert!(words.contains(&path), "{words:?}");
                // The same holds for a request to the master.
                let asked = host.to_master(carrier, None);
                let asked: Vec<String> = asked
                    .as_std()
                    .get_args()
                    .map(|word| word.to_string_lossy().into_owned())
                    .collect();
                assert_eq!(&asked[..6], &RIDING[..], "{asked:?}");
                assert!(asked.contains(&path), "{asked:?}");
                // A profile with a key in the vault forwards no agent on
                // any call, also not over the shared connection.
                if matches!(host.profile.login, SshLogin::VaultKey { .. }) {
                    assert!(words.iter().any(|word| word == "ForwardAgent=no"));
                }
            }
            // The login is the one call that may: it makes the connection,
            // through the jump host if there is one.
            let mut login = host.options_on(NO_CONNECTION);
            login.extend(host.making());
            assert!(!could_log_in(&login).is_empty());
        }
    }

    #[test]
    fn a_shell_without_a_session_does_not_start_where_the_connection_is_gone() {
        // No socket of a shared connection there: the shell would have to
        // log in by itself, and it does not start at all.
        for host in every_kind_of_host() {
            let place = host.place_by_count().expect("a place");
            let spec = SessionSpec {
                session: None,
                command: None,
                directory: None,
                size: PtySize {
                    columns: 80,
                    rows: 24,
                },
                scrollback: 100,
                isolated: false,
            };
            match host.open_with_mark(&place, spec, None) {
                Err(HostError::Spawn(said)) => assert_eq!(said, MASTER_GONE),
                Err(other) => panic!("{other:?}"),
                Ok(_) => panic!("a shell started without its connection"),
            }
        }
    }

    /// The values of every `-o name=…` of these words, in order.
    fn option_values(words: &[String], name: &str) -> Vec<String> {
        let prefix = format!("{name}=");
        words
            .windows(2)
            .filter(|pair| pair[0] == "-o")
            .filter_map(|pair| pair[1].strip_prefix(&prefix).map(str::to_owned))
            .collect()
    }

    #[test]
    fn the_ssh_to_a_jump_host_names_its_agent_and_never_inherits_the_logins() {
        // Mimir's agent of a login lives below the runtime directory; `ssh`
        // puts the value of its own `IdentityAgent` into `SSH_AUTH_SOCK`
        // for its `ProxyCommand`, so a jump `ssh` that names none would ask
        // Mimir's agent (finding V4).
        let mimirs = "/run/user/1000/mimir-rs/ssh-keys/0123456789abcdef/agent.sock";
        let users = Path::new("/run/user/1000/keyring/ssh");
        let jump = SshJump {
            host: "bastion.invalid".to_owned(),
            port: 22,
            user: String::new(),
            auth: SshAuth::Agent,
            key_path: String::new(),
        };
        for login in [
            SshLogin::Configured,
            SshLogin::VaultKey {
                key: "k".to_owned(),
                ignore_forward_agent: false,
            },
            SshLogin::HardwareKey {
                key: "k".to_owned(),
            },
        ] {
            let profile = SshProfile {
                id: "0123456789abcdef0123456789abcdef".to_owned(),
                host: "target.invalid".to_owned(),
                user: "dev".to_owned(),
                jump: Some(jump.clone()),
                login,
                ..SshProfile::default()
            };
            for agent in [true, false] {
                let client = SshClient {
                    program: "ssh".into(),
                    config: Some("/dev/null".into()),
                    known_hosts: Some("/k/known_hosts".into()),
                    own_known_hosts: None,
                    agent,
                    control_directory: "/nonexistent/control".into(),
                };
                for given in [
                    Some(users),
                    None,
                    // A path `ssh` would read as something else is not given.
                    Some(Path::new("/tmp/my agent/sock")),
                    Some(Path::new("/tmp/$HOME/sock")),
                ] {
                    let words = jump_words_with(&profile, &jump, &client, given).unwrap();
                    let agents = option_values(&words, "IdentityAgent");
                    let expected = if agent && given == Some(users) {
                        users.to_str().unwrap()
                    } else {
                        "none"
                    };
                    assert_eq!(agents, [expected], "{words:?}");
                    assert_eq!(option_values(&words, "ForwardAgent"), ["no"], "{words:?}");
                    assert!(
                        !words.iter().any(|word| word.contains("mimir-rs/ssh-keys")
                            || word.contains(mimirs)),
                        "{words:?}"
                    );
                }
            }
        }
        // The line `ssh` runs is made of the same words.
        let profile = SshProfile {
            id: "0123456789abcdef0123456789abcdef".to_owned(),
            host: "target.invalid".to_owned(),
            user: "dev".to_owned(),
            jump: Some(jump),
            ..SshProfile::default()
        };
        let host = SshHost::new(profile, SshClient::for_user("/nonexistent/control".into()))
            .expect("a good profile");
        let line = host.jump.as_deref().unwrap();
        assert!(line.contains("'-o' 'IdentityAgent="), "{line}");
        assert!(line.contains("'-o' 'ForwardAgent=no'"), "{line}");
    }

    /// A profile that was changed gets a host of its own (`Core`), while the
    /// panes the old one opened still run on the same tmux server: both
    /// keep to one gate, and so do the panes on every shared connection.
    #[test]
    fn every_host_value_for_one_machine_keeps_to_one_gate_of_its_tmux_server() {
        let profile = SshProfile {
            id: "0123456789abcdef0123456789abcdef".to_owned(),
            host: "gate.invalid".to_owned(),
            user: "dev".to_owned(),
            ..SshProfile::default()
        };
        let client = SshClient::for_user("/nonexistent/control".into());
        let before = SshHost::new(profile.clone(), client.clone()).expect("a good profile");
        let changed = SshProfile {
            jump: Some(SshJump {
                host: "bastion.invalid".to_owned(),
                port: 22,
                user: String::new(),
                auth: SshAuth::Agent,
                key_path: String::new(),
            }),
            ..profile.clone()
        };
        let after = SshHost::new(changed, client.clone()).expect("a good profile");
        assert!(Arc::ptr_eq(&before.gate, &after.gate));

        let elsewhere = SshProfile {
            user: "other".to_owned(),
            ..profile
        };
        let elsewhere = SshHost::new(elsewhere, client).expect("a good profile");
        assert!(!Arc::ptr_eq(&before.gate, &elsewhere.gate));
    }

    #[test]
    fn mimirs_own_file_of_known_hosts_is_read_as_a_global_file_never_as_the_users() {
        let profile = SshProfile {
            id: "0123456789abcdef0123456789abcdef".to_owned(),
            host: "target.invalid".to_owned(),
            user: "dev".to_owned(),
            jump: Some(SshJump {
                host: "bastion.invalid".to_owned(),
                port: 22,
                user: String::new(),
                auth: SshAuth::Agent,
                key_path: String::new(),
            }),
            ..SshProfile::default()
        };
        let mut client = SshClient::for_user("/nonexistent/control".into());
        client.own_known_hosts = Some("/data/mimir-rs/known_hosts".into());
        let host = SshHost::new(profile.clone(), client.clone()).expect("a good profile");
        // The files of the system first, then Mimir's; no file of the
        // user is named, so ssh keeps writing where it writes.
        let global = "GlobalKnownHostsFile=/etc/ssh/ssh_known_hosts \
                      /etc/ssh/ssh_known_hosts2 /data/mimir-rs/known_hosts";
        let options: Vec<String> = host
            .options_on(NO_CONNECTION)
            .iter()
            .map(|word| word.to_string_lossy().into_owned())
            .collect();
        assert!(options.iter().any(|word| word == global), "{options:?}");
        assert!(
            !options
                .iter()
                .any(|word| word.contains("UserKnownHostsFile")),
            "{options:?}"
        );
        // The jump host reads it the same way.
        let jump = host.jump.as_deref().unwrap();
        assert!(jump.contains(&format!("'-o' '{global}'")), "{jump}");
        assert!(!jump.contains("UserKnownHostsFile"), "{jump}");

        // A path ssh would read as more than one file is not taken.
        client.own_known_hosts = Some("/data/my files/known_hosts".into());
        assert!(matches!(
            SshHost::new(profile, client),
            Err(HostError::Invalid(_))
        ));
        assert!(!SshClient::takes_path(Path::new(
            "/data/my files/known_hosts"
        )));
        assert!(SshClient::takes_path(Path::new(
            "/data/mimir-rs/known_hosts"
        )));
    }

    #[test]
    fn a_jump_host_that_asks_for_a_password_is_told_to_use_no_key() {
        let host = behind_a_jump_host(SshJump {
            host: "bastion.invalid".to_owned(),
            port: 22,
            user: "ops".to_owned(),
            auth: SshAuth::Password,
            key_path: String::new(),
        });
        let jump = host.jump.as_deref().unwrap();
        assert!(
            jump.contains("'-o' 'PreferredAuthentications=password,keyboard-interactive'"),
            "{jump}"
        );
        assert!(jump.contains("'-o' 'PubkeyAuthentication=no'"), "{jump}");
        assert!(jump.ends_with("'-p' '22' '-l' 'ops' '-W' '[%h]:%p' '--' 'bastion.invalid'"));
        assert!(!jump.contains("'-i'"), "{jump}");
    }

    #[test]
    fn the_connections_of_one_host_have_sockets_of_one_length_that_differ_by_their_number() {
        let host = behind_a_jump_host(SshJump {
            host: "bastion.invalid".to_owned(),
            port: 22,
            user: String::new(),
            auth: SshAuth::Agent,
            key_path: String::new(),
        });
        let new = |carrier| host.new_socket(carrier).expect("a path");
        let (first, second, last) = (new(0), new(1), new(99));
        assert_eq!(first.len(), host.connections.len());
        assert_eq!(first.len(), second.len());
        assert_eq!(first.len(), last.len());
        // The start of the id is still there for whoever looks into the
        // directory, with the number behind it.
        for (socket, number) in [(&first, "00-"), (&second, "01-"), (&last, "99-")] {
            let start = format!("/0123456789abcd{number}");
            assert!(socket.contains(&start), "{socket}");
        }
        // The name of one does not say the name of the next.
        let end = |socket: &str| socket[socket.len() - 16..].to_owned();
        assert_ne!(end(&first), end(&second));
        assert_ne!(end(&first), end(&last));
        // Finding R11 of the seventh review: nor does the name of one login
        // say that of the next one, or the name the host has in this run.
        assert_ne!(new(0), first);
        assert_ne!(first, host.connections);
        assert!(host.new_socket(MAX_CONNECTIONS).is_err());
    }

    /// Finding Q10 of the sixth review: a connection that stands is used
    /// without a question, so nobody may know its name before it stands. The
    /// name follows from the profile and from what this run drew by lot;
    /// within a run the same way has the same name.
    ///
    /// On the old code the name followed from the profile alone, which any
    /// process of the user can read, so that an `ssh -M -S <name>` to another
    /// host got the next pane of the profile.
    #[test]
    fn the_name_of_a_connection_cannot_be_known_from_its_profile() {
        let jump = |host: &str| SshJump {
            host: host.to_owned(),
            port: 22,
            user: String::new(),
            auth: SshAuth::Agent,
            key_path: String::new(),
        };
        let host = behind_a_jump_host(jump("bastion.invalid"));
        let again = behind_a_jump_host(jump("bastion.invalid"));
        assert_eq!(host.connection_name(), again.connection_name());
        let other = behind_a_jump_host(jump("other.invalid"));
        assert_ne!(host.connection_name(), other.connection_name());

        // Another run, the same way: another name.
        let (one, two) = (way_digest(&[1; 32], "way"), way_digest(&[2; 32], "way"));
        assert_ne!(numbered(&one, 0), numbered(&two, 0));
        assert_eq!(numbered(&one, 0).len(), NUMBERED_LENGTH);
        // And this run did draw one.
        let run = run_part().expect("random bytes");
        assert_ne!(run, &[0; 32]);
        assert_eq!(run_part(), Some(run));
    }

    /// Finding M17 of the council: the user's own settings are the input of
    /// the scripts that take them, never a word of one.
    #[test]
    fn the_own_settings_are_read_from_the_input_and_no_word_of_a_command() {
        assert!(SETTINGS_LOAD.ends_with("load-buffer -b \"mimir-rc-$1\" -"));
        assert!(OWN_SHELL.contains("own=$(head -c \"$1\"; echo x)"));
        for script in [SETTINGS_LOAD, SETTINGS_DROP, OWN_SHELL, OWN_SHELL_IN_TMUX] {
            assert!(!script.contains("$2"), "{script}");
            // A login shell that is a csh takes no line break and no `!`.
            assert!(!script.contains('\n') && !script.contains('!'), "{script}");
        }
        // What the script prints when it is ready is what Mimir waits for.
        assert!(OWN_SHELL.contains(r#"printf "\033]mimir;settings\007""#));
        assert_eq!(SETTINGS_READY, b"\x1b]mimir;settings\x07");
    }

    /// `ForwardAgent yes` for every host, as many settings have it: told of
    /// a pane that asks for it, and not where Mimir switches it off.
    #[tokio::test]
    async fn settings_that_forward_the_agent_are_told_by_what_a_session_starts_with() {
        let place = tempfile::tempdir().unwrap();
        let config = place.path().join("ssh_config");
        let host = |login| {
            let profile = SshProfile {
                id: "0123456789abcdef0123456789abcdef".to_owned(),
                host: "target.invalid".to_owned(),
                user: "dev".to_owned(),
                login,
                ..SshProfile::default()
            };
            let client = SshClient {
                program: "ssh".into(),
                config: Some(config.clone()),
                known_hosts: Some("/k/known_hosts".into()),
                own_known_hosts: None,
                agent: false,
                control_directory: "/nonexistent/control".into(),
            };
            SshHost::new(profile, client).unwrap()
        };
        std::fs::write(&config, "Host *\n  ForwardAgent yes\n").unwrap();
        let listed = host(SshLogin::Configured);
        assert!(listed.forwards_agent().await);
        let vault = SshLogin::VaultKey {
            key: "k".to_owned(),
            ignore_forward_agent: true,
        };
        assert!(!host(vault).forwards_agent().await);
        std::fs::write(&config, "Host other\n  ForwardAgent yes\n").unwrap();
        assert!(!host(SshLogin::Configured).forwards_agent().await);
        // The answer holds for a while.
        assert!(listed.forwards_agent().await);
    }

    #[test]
    fn another_jump_host_is_another_connection() {
        let jump = |host: &str| SshJump {
            host: host.to_owned(),
            port: 22,
            user: String::new(),
            auth: SshAuth::Agent,
            key_path: String::new(),
        };
        let one = behind_a_jump_host(jump("one.invalid"));
        let other = behind_a_jump_host(jump("other.invalid"));
        let again = behind_a_jump_host(jump("one.invalid"));
        assert_ne!(one.connections, other.connections);
        assert_eq!(one.connections, again.connections);
    }

    #[test]
    fn sessions_are_kept_only_by_a_tmux_that_is_new_enough() {
        for new_enough in [
            "tmux 3.2",
            "tmux 3.2a\n",
            "tmux 3.3a",
            "tmux 3.10",
            "tmux 4.0",
            "tmux next-3.4",
        ] {
            assert!(tmux_keeps_sessions(new_enough), "{new_enough}");
        }
        for too_old in [
            "tmux 3.1c",
            "tmux 3.0a",
            "tmux 2.9a",
            "tmux 1.8",
            "tmux next-3.1",
        ] {
            assert!(!tmux_keeps_sessions(too_old), "{too_old}");
        }
        // What cannot be read is not trusted: not a name without a
        // number, not another program, not nothing.
        for unreadable in [
            "tmux master",
            "tmux openbsd-7.4",
            "tmux",
            "",
            "screen 4.9",
            "tmux x3.4",
            "tmux 3",
            "tmux .4",
            "3.4",
        ] {
            assert!(!tmux_keeps_sessions(unreadable), "{unreadable}");
        }
    }

    #[test]
    fn the_listing_of_a_host_is_read_as_data_and_only_whole_plain_lines_count() {
        let file = |name: &str, modified_ms: u64, size: u64| FileInfo {
            name: name.to_owned(),
            modified_ms,
            size,
        };
        let listed = [
            "1700000000 5 ./one.jsonl/",
            // A name may start with a dash or a dot.
            "1700000060 0 ./-dash/",
            "1700000120 1 ./.hidden/",
            // A time before the epoch is the epoch, a time beyond what
            // can be counted in milliseconds is the last one.
            "-5 3 ./before-the-epoch/",
            "18446744073709551615 1 ./far/",
            // A name that is not plain is left out.
            "1700000000 1 ./not plain/",
            "1700000000 1 ./é/",
            "1700000000 1 ./$HOME/",
            "1700000000 1 ./../",
            "1700000000 1 ./a/b/",
            "1700000000 1 ./cr\r/",
            // A name with a line break in it makes two lines, and neither
            // is a whole one.
            "1700000000 1 ./line",
            "break.jsonl/",
            // What is not of the form of the script is left out.
            "1700000000 1 no-dot-slash/",
            "1700000000 1 ./no-slash-at-the-end",
            "1700000000 ./no-size/",
            "x 1 ./no-time/",
            "1700000000 y ./no-size-either/",
            "+1700000000 1 ./signed/",
            "1700000000 +1 ./signed-size/",
            "1700000000 99999999999999999999 ./too-large/",
            "1700000000  1 ./two-blanks/",
            "",
            "total 12",
        ]
        .join("\n");

        assert_eq!(
            listed_files(listed.as_bytes()),
            [
                file("one.jsonl", 1_700_000_000_000, 5),
                file("-dash", 1_700_000_060_000, 0),
                file(".hidden", 1_700_000_120_000, 1),
                file("before-the-epoch", 0, 3),
                file("far", u64::MAX, 1),
            ]
        );
        assert!(listed_files(b"").is_empty());
        // Bytes that are no text do not make it fail.
        assert!(listed_files(b"1700000000 1 ./\xff/\n\xff\xfe").is_empty());
    }

    #[test]
    fn a_host_lists_no_more_files_than_the_most() {
        let listed: String = (0..MAX_LISTED_FILES + 5)
            .map(|number| format!("1700000000 1 ./{number}.jsonl/\n"))
            .collect();

        let files = listed_files(listed.as_bytes());

        assert_eq!(files.len(), MAX_LISTED_FILES);
        assert_eq!(files[0].name, "0.jsonl");
    }

    #[test]
    fn the_names_of_a_path_reach_the_host_as_words_and_never_as_script() {
        // The scripts are fixed: nothing of a path is ever part of them.
        // A name is a word of its own on the line for the host, quoted,
        // and the scripts put `./` before it wherever a program sees it.
        let line = remote_command(READ_END, &["100", ".claude", "-srv-work", "a.jsonl"]).unwrap();
        assert!(
            line.ends_with(" mimir '100' '.claude' '-srv-work' 'a.jsonl'"),
            "{line}"
        );
        for script in [LIST_FILES, READ_END] {
            // Every use of a name in a test or a program has `./` before
            // it, so that a dash at its start is no option.
            assert!(!script.contains(" \"$name\"") && !script.contains(" \"$1\""));
            assert!(script.contains("./$"), "{script}");
        }
        // Each script is one word for the login shell of the host, which
        // may be any shell: no line break and no exclamation mark in it.
        for script in [
            INSTALLED,
            FIRST_PROCESS,
            PROCESSES,
            WORKING_DIRECTORY,
            REMOTE_ORIGIN,
            GIT_HEAD,
            GIT_TOP,
            LIST_FILES,
            READ_END,
        ] {
            assert!(!script.contains(['\n', '!']), "{script}");
        }
    }

    /// Finding P10, for a host: every script that asks Git asks it with the
    /// programs of a repository's configuration off, and no other way.
    #[test]
    fn git_on_a_host_is_asked_with_everything_off_that_a_repository_could_start() {
        for script in [REMOTE_ORIGIN, GIT_HEAD, GIT_TOP] {
            let asked = script.strip_prefix(git_on_host!()).expect(script);
            assert!(asked.contains("g -C \"$1\""), "{script}");
            assert!(!asked.contains("git -C"), "{script}");
        }
        for off in [
            "--no-pager",
            "-c core.fsmonitor=false",
            "-c core.hooksPath=/dev/null",
            "GIT_NO_LAZY_FETCH=1",
            "GIT_ALLOW_PROTOCOL=none",
            "GIT_OPTIONAL_LOCKS=0",
        ] {
            assert!(git_on_host!().contains(off), "{off}");
        }
    }

    #[test]
    fn only_a_code_that_says_so_means_that_the_host_lacks_a_program() {
        for lacking in [LACKING, 126, 127] {
            assert!(host_lacks(lacking), "{lacking}");
        }
        // Not found there, a failure of the program, a failure of `ssh`.
        for other in [0, 1, 2, NOT_THERE, 125, SSH_FAILED, -1] {
            assert!(!host_lacks(other), "{other}");
        }
    }

    #[test]
    fn a_word_is_quoted_so_that_a_shell_gives_it_back_unchanged() {
        assert_eq!(quoted("plain").unwrap(), "'plain'");
        assert_eq!(quoted("").unwrap(), "''");
        assert_eq!(quoted("two words").unwrap(), "'two words'");
        assert_eq!(quoted("it's").unwrap(), r"'it'\''s'");
        assert_eq!(quoted("$HOME `id` *").unwrap(), "'$HOME `id` *'");
        assert!(quoted("a\0b").is_err());
    }

    #[test]
    fn the_line_for_the_host_names_the_script_and_then_its_words() {
        assert_eq!(
            remote_command("exec \"$@\"", &["echo", "a b"]).unwrap(),
            "exec /bin/sh -c 'exec \"$@\"' mimir 'echo' 'a b'"
        );
    }

    /// Finding M19 of the council: the login shell of the host hands a
    /// script on as one word in single quotes. A csh or tcsh ends such a
    /// word at a line break and reads a `!` in it.
    #[test]
    fn no_script_has_a_line_break_or_an_exclamation_mark_for_a_login_shell_that_is_a_csh() {
        let source = include_str!("ssh.rs");
        let code = &source[..source.find("#[cfg(test)]\nmod tests").expect("the tests")];
        let mut seen = 0;
        for (start, _) in code.match_indices("&str = r#") {
            let text = &code[start + "&str = r".len()..];
            let hashes = text.len() - text.trim_start_matches('#').len();
            let end = format!("\"{};", "#".repeat(hashes));
            let script = &text[hashes + 1..];
            let script = &script[..script.find(&end).expect("its end")];
            assert!(!script.contains(['\n', '!']), "{script}");
            seen += 1;
        }
        assert!(seen > 20, "{seen}");
    }

    #[test]
    fn the_scripts_about_hooks_take_every_path_as_a_word_of_their_own() {
        let scripts = [
            HOOKED_START,
            HOOKED_SHELL,
            HOOK_SENDER,
            HOOK_DEADLINE,
            PREPARE_HOOK_SOCKET,
            REMOVE_HOOK_SOCKET,
            CHECK_HOOK_SOCKET,
            READ_SETTINGS,
            WRITE_SETTINGS,
            SESSION_MARK,
        ];
        for script in scripts {
            // One line, no single quote and no exclamation mark: the
            // login shell of the host hands it on as one word.
            assert!(!script.contains('\n'), "{script}");
            assert!(!script.contains('\''), "{script}");
            assert!(!script.contains('!'), "{script}");
            // The names and paths it is given are words, never spliced in.
            for name in [".claude", "settings.json", ".mimir-rs", "hook-"] {
                assert!(!script.contains(name), "{name} in {script}");
            }
        }
        // The socket of the hooks stays in a fresh environment.
        assert!(FRESH_ENVIRONMENT.contains(" MIMIR_HOOK_SOCKET "));
        // Each script that writes on the host refuses a link first.
        assert!(PREPARE_HOOK_SOCKET.starts_with(
            "PATH=/usr/local/bin:/usr/bin:/bin:$PATH; export PATH; cd -- \"$HOME\" || exit 125; umask 077;"
        ));
        assert!(WRITE_SETTINGS.contains("if [ -L \"$d\" ]; then exit 46; fi;"));
        assert!(WRITE_SETTINGS.contains("if [ -L \"$f\" ]; then exit 46; fi;"));
    }

    /// Runs [`WRITE_SETTINGS`] as the host would, below a home made for the
    /// test, with `cp` as the body of a function in the place of that
    /// program. Gives back the exit code.
    fn write_settings_as(
        home: &Path,
        old: Option<&[u8]>,
        new: &[u8],
        cp: Option<&str>,
        backup: &str,
    ) -> i32 {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        // The script looks in the places of the system first; a function
        // of the shell goes before those.
        let script = match cp {
            Some(body) => format!("cp() {{ {body}; }}; {WRITE_SETTINGS}"),
            None => WRITE_SETTINGS.to_owned(),
        };
        assert!(std::fs::metadata(home).unwrap().permissions().mode() & 0o022 == 0);
        let mut child = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .arg("mimir")
            .args([".claude", "settings.json"])
            .arg(old.map_or_else(|| "none".to_owned(), |bytes| bytes.len().to_string()))
            .arg(new.len().to_string())
            .arg(backup)
            .env("HOME", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut input = old.unwrap_or_default().to_vec();
        input.extend_from_slice(new);
        // A script that refuses reads nothing.
        let _ = child.stdin.take().unwrap().write_all(&input);
        child.wait().unwrap().code().unwrap()
    }

    fn write_settings(home: &Path, old: Option<&[u8]>, new: &[u8], cp: Option<&str>) -> i32 {
        write_settings_as(home, old, new, cp, "replace")
    }

    /// Finding M10 of the council: the second write put a file with
    /// Mimir's entries in the place of the one from before Mimir.
    #[test]
    fn the_backup_from_before_mimir_stays_through_every_later_write() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let backup = home.join(".claude/settings.json.mimir-backup");
        assert_eq!(write_settings(home, None, b"before", None), 0);
        assert!(!backup.exists());
        assert_eq!(write_settings(home, Some(b"before"), b"ours", None), 0);
        assert_eq!(std::fs::read(&backup).unwrap(), b"before");
        let keep = |old: &[u8], new: &[u8]| write_settings_as(home, Some(old), new, None, "keep");
        assert_eq!(keep(b"ours", b"ours again"), 0);
        assert_eq!(std::fs::read(&backup).unwrap(), b"before");
        // Without one there is a copy of the old file at least.
        std::fs::remove_file(&backup).unwrap();
        assert_eq!(keep(b"ours again", b"after"), 0);
        assert_eq!(std::fs::read(&backup).unwrap(), b"ours again");
        assert_eq!(
            names_in_claude(home),
            ["settings.json", "settings.json.mimir-backup"]
        );
    }

    /// The names in `~/.claude` below this home, sorted.
    fn names_in_claude(home: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(home.join(".claude"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Findings M16 and V6 of the council.
    #[test]
    fn the_settings_are_written_only_where_nobody_else_writes_and_leave_nothing_beside() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let claude = home.join(".claude");
        let file = claude.join("settings.json");
        let mode = |bits: u32| {
            std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(bits)).unwrap();
        };
        // Made anew, for the user alone.
        assert_eq!(write_settings(home, None, b"{\"a\":1}", None), 0);
        assert_eq!(std::fs::read(&file).unwrap(), b"{\"a\":1}");
        let made = std::fs::metadata(&claude).unwrap().permissions().mode();
        assert_eq!(made & 0o777, 0o700);
        // Writable for everyone: refused, and nothing is written.
        for bits in [0o777, 0o1777, 0o702] {
            mode(bits);
            assert_eq!(
                write_settings(home, Some(b"{\"a\":1}"), b"{}", None),
                50,
                "{bits:o}"
            );
            assert_eq!(std::fs::read(&file).unwrap(), b"{\"a\":1}");
            assert_eq!(names_in_claude(home), ["settings.json"]);
        }
        // Readable for others, as Claude Code makes it, is no reason.
        mode(0o755);
        assert_eq!(write_settings(home, Some(b"{\"a\":1}"), b"{}", None), 0);
        assert_eq!(std::fs::read(&file).unwrap(), b"{}");
        // Nothing but the file and its backup is left.
        assert_eq!(
            names_in_claude(home),
            ["settings.json", "settings.json.mimir-backup"]
        );
    }

    /// Findings M16 and V6 of the council: what Claude Code writes into the
    /// file while Mimir prepares the new one was overwritten.
    #[test]
    fn a_settings_file_that_changes_while_the_new_one_is_prepared_is_not_overwritten() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let file = home.join(".claude/settings.json");
        std::fs::create_dir(home.join(".claude")).unwrap();
        std::fs::write(&file, b"{}").unwrap();
        // `cp` runs between the two comparisons: here it is also the
        // program that writes the file meanwhile.
        let meanwhile = "command cp \"$@\"; printf changed >| \"$f\"";
        assert_eq!(
            write_settings(home, Some(b"{}"), b"{\"b\":2}", Some(meanwhile)),
            48
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"changed");
        assert_eq!(names_in_claude(home), ["settings.json"]);
    }

    #[test]
    fn the_socket_of_the_hooks_is_checked_at_the_first_question_then_every_thirty_seconds() {
        assert_eq!(SOCKET_CHECK_INTERVAL, Duration::from_secs(30));
        let start = Instant::now();
        // Never checked since it was forwarded: at once.
        assert!(socket_check_due(None, start));
        // Then not before the interval is over, and then again.
        assert!(!socket_check_due(Some(start), start));
        let almost = start + SOCKET_CHECK_INTERVAL - Duration::from_millis(1);
        assert!(!socket_check_due(Some(start), almost));
        assert!(socket_check_due(Some(start), start + SOCKET_CHECK_INTERVAL));
        assert!(socket_check_due(
            Some(start),
            start + 3 * SOCKET_CHECK_INTERVAL
        ));
        // A check that is later than now (it cannot be, but if it were)
        // does not make one due.
        assert!(!socket_check_due(
            Some(start + Duration::from_secs(5)),
            start
        ));
    }

    #[test]
    fn the_master_of_a_connection_is_known_by_the_number_it_says() {
        assert_eq!(master_process(b"Master running (pid=4711)\r\n"), Some(4711));
        assert_eq!(master_process(b"Master running (pid=4711)"), Some(4711));
        for said in [
            &b""[..],
            b"Master running\r\n",
            b"Master running (pid=)\r\n",
            b"Master running (pid=0)\r\n",
            b"Master running (pid=-1)\r\n",
            b"Master running (pid=12a)\r\n",
            b"Master running (pid=99999999999)\r\n",
            b"\xff(pid=1)",
        ] {
            assert_eq!(master_process(said), None, "{said:?}");
        }
    }

    /// Where the words that keep the history in no file stand in a
    /// program, if they do: `env` with both settings, right before what
    /// it starts.
    fn history_off_at(words: &[String]) -> Option<usize> {
        words
            .windows(NO_HISTORY.len())
            .position(|window| window.iter().zip(NO_HISTORY).all(|(word, off)| word == off))
    }

    /// Owner's decision D6 (22 December 2026): the shell of a pane that
    /// begins isolated (every pane of a server) keeps its history in no
    /// file, whichever way the profile starts it; a normal pane's shell
    /// starts as before.
    #[test]
    fn the_shell_of_a_pane_that_begins_isolated_keeps_its_history_in_no_file() {
        // The host's own start: as the login shell, behind the settings.
        let host = shell_program(None, SshShell::Host, true).expect("a program");
        let at = history_off_at(&host).expect("no history file");
        assert_eq!(at, 0, "{host:?}");
        assert_eq!(
            host[at + NO_HISTORY.len()..],
            ["/bin/sh", "-c", LOGIN_SHELL, "mimir"]
        );
        // Normal: the host's own start, untouched.
        assert_eq!(shell_program(None, SshShell::Host, false), None);

        // The clean shell: the settings inside the environment made anew,
        // where `env -i` cannot take them away again.
        let clean = shell_program(None, SshShell::Clean, true).expect("a program");
        let fresh = clean
            .iter()
            .position(|word| word == FRESH_ENVIRONMENT)
            .expect("an environment made anew");
        let at = history_off_at(&clean).expect("no history file");
        assert!(at > fresh, "{clean:?}");
        assert_eq!(
            clean[at + NO_HISTORY.len()..],
            ["/bin/sh", "-c", CLEAN_SHELL, "mimir"]
        );
        let normal = shell_program(None, SshShell::Clean, false).expect("a program");
        assert_eq!(history_off_at(&normal), None, "{normal:?}");
        assert_eq!(normal, afresh(&["/bin/sh", "-c", CLEAN_SHELL, "mimir"]));

        // The user's own settings: the same, for the bash that reads them.
        let own = own_program(OWN_SHELL, "settings", true);
        let at = history_off_at(&own).expect("no history file");
        assert_eq!(own[at + NO_HISTORY.len()], "bash", "{own:?}");
        assert_eq!(
            history_off_at(&own_program(OWN_SHELL, "settings", false)),
            None
        );

        // A program that was named is started as it was named.
        let named = vec!["htop".to_owned()];
        assert_eq!(
            shell_program(Some(named.clone()), SshShell::Clean, true),
            Some(named)
        );
        // Every shell Mimir knows is held: bash, sh and zsh by HISTFILE,
        // fish by fish_history, each set empty.
        assert_eq!(NO_HISTORY, ["/usr/bin/env", "HISTFILE=", "fish_history="]);
    }
}
