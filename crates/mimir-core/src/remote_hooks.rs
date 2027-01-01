//! The hooks of Claude Code on an SSH host: what Mimir writes into
//! `~/.claude/settings.json` there, the command each entry runs, and the
//! socket on this machine that the events reach over the connection.
//!
//! The main case of Mimir is an agent on an SSH host ("Hooks über SSH" in
//! `docs/SPEC.md`). Only on the user's wish (the switch of the profile,
//! off by default) does Mimir touch the host for it:
//!
//! - **The way of an event.** On connect the master of the connection
//!   forwards a Unix socket on the host to a socket of this machine in the
//!   private directory beside `hook.sock` (one per connection,
//!   [`RemoteHookServer`]). No port, no service, nothing that listens but
//!   that socket. The panes of the host get its path in
//!   `MIMIR_HOOK_SOCKET` beside their mark `MIMIR_PANE_MARK`.
//! - **One socket per profile and device** ([`socket_name`]):
//!   `$HOME/.mimir-rs/hook-<profile>-<device>.sock`, the directory 0700.
//!   Fixed for a profile on this device, so that a session in tmux on the
//!   host, which keeps its environment, finds the way again after a new
//!   connect; another Mimir with the same profile (another device) has a
//!   socket of its own, and no Mimir ever removes another device's. The
//!   events of a pane go to the Mimir that opened it.
//! - **The command on the host is no program of Mimir's** ([`hook_command`]):
//!   it throws the input of Claude Code away unread and sends one line of
//!   fixed words that Mimir wrote at setup, with the mark of the pane, by
//!   `perl` or `python3` (a shell cannot open a Unix socket). It always
//!   ends with 0 and prints nothing, within two seconds; without the socket
//!   at once. So nothing an agent said leaves the host: no prompt, no tool,
//!   no session, no path.
//! - **What proves the pane.** Nothing but the way: an event counts for
//!   the connection it came over ([`HookServing`] knows the profile) and
//!   for a pane of exactly that host with exactly the mark it names. An
//!   unknown mark is dropped; there is no "exactly one pane" as on this
//!   machine. Every process of the user on the host can forge an event for
//!   a pane of that host; none can reach another host, another profile, a
//!   permission or an AI client.
//! - **Limits.** A line of at most 4096 bytes, one second to read it; by
//!   pane 50 lines a second, a short queue, and places of their own for
//!   the checks ([`limits`]). What is beyond is dropped and counted, for
//!   the host and for the pane it was for.
//! - **The file on the host** is read and written over the side channel of
//!   the connection with fixed scripts (`crate::ssh`), by the rules of the
//!   local file ([`crate::claude_hooks`]): only the member `hooks` is
//!   replaced, a link, a file of another user, an invalid file or one with
//!   two members `hooks` is never written, one that changed since it was
//!   read neither, a backup beside it. Removing gives back exactly what was
//!   there before the setup when nothing else changed ([`plan`]).

use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mimir_proto::control::RefusalCode;
use mimir_proto::ssh::{HookMode, HostAgents};
use mimir_proto::{
    HookSenderKind, HostFileAfter, HostFileProblem, HostFileReadOnly, HostHookEntry,
    HostHooksChange, HostHooksPlan, HostHooksProblem, HostSettingsFile, PaneId, RecordLevel,
};
use serde_json::{json, Map, Value};
use tokio::io::AsyncWriteExt;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::access_server::remove_socket;
use crate::audit::AuditLog;
use crate::claude_hooks::{self, shell_word, EditError, Seen, RECOMMENDED_TIMEOUT};
use crate::core::CoreLink;
use crate::hook_server::{self, Answered, Found, Line, Loss, Recorded};
use mimir_agents::claude::HookEventName;

use crate::hooks;
use crate::pane_mark::PaneMark;

mod entry;
pub mod inventory;
pub mod limits;
mod line_ids;
pub mod mark;
mod standing;
// Behind a path, so that the text up to the tests of this file stays one
// piece for the checks that read it (`tests/instance.rs`).
#[cfg(test)]
#[path = "remote_hooks/rules_note_tests.rs"]
mod rules_note_tests;

pub use entry::{CheckParts, SeenChecks, WantedCheck};
pub(crate) use standing::holds_something;
pub use standing::{HostRead, LastSeen, Noticed, OnHost, Wanted};

/// The agent whose hooks this module sets up on a host. Everything here is
/// its own way until it moves into the adapter of that agent (`docs/SPEC.md`,
/// "Agenten über Adapter"); what is kept about it carries its id.
pub const AGENT: mimir_agents::AgentKind = mimir_agents::AgentKind::ClaudeCode;

/// The directory below the home on the host that holds the sockets of this
/// instance.
pub fn remote_directory() -> String {
    crate::instance::current().host_directory()
}
/// The directory of Claude Code below the home on the host, and its file.
pub const CLAUDE_DIRECTORY: &str = ".claude";
pub const SETTINGS_FILE: &str = "settings.json";
/// Lines one pane of a forwarded socket has room for in a second, and as
/// many for the lines that name no pane of the host; more are dropped and
/// counted ([`limits`]).
pub const MAX_EVENTS_PER_SECOND: u32 = 50;
/// Hooks served at once on the socket of this machine. A forwarded socket
/// has its own bounds ([`limits`]).
pub const MAX_CONNECTIONS: usize = hook_server::MAX_CONNECTIONS;
/// The longest path of a socket, here and on the host: a Unix socket has
/// room for 107 bytes, and `ssh` wants some to spare.
pub const MAX_SOCKET_PATH: usize = 100;
/// The directory of the sockets that forwarded hooks lead to, beside the
/// socket of the hooks of this machine. A directory of its own because no
/// program in a pane has business there: the box of a pane hides it
/// (`crate::pane_box`), and a file in the directory of the sockets that stay
/// could not be hidden for good.
pub const HOST_SOCKETS: &str = "hosts";

/// Where those sockets are, for the socket of the hooks of this machine.
pub fn sockets_of_hosts(hook_socket: &Path) -> Option<PathBuf> {
    Some(hook_socket.parent()?.join(HOST_SOCKETS))
}
/// The kinds of notices of Claude Code whose `Notification` gets an entry
/// of its own: what the local hooks read of `notification_type` comes over
/// SSH by the matcher of the group.
pub const NOTICE_KINDS: [&str; 4] = [
    "permission_prompt",
    "elicitation_dialog",
    "agent_needs_input",
    "idle_prompt",
];
/// The longest path of a sender that is written into a command.
const MAX_SENDER_PATH: usize = 255;

/// How many hex digits of the id of a device name its socket on a host:
/// 64 bits tell the devices of one user apart, and the path stays short
/// enough for a Unix socket below a home of usual length.
pub const DEVICE_DIGITS: usize = 16;

/// How much of the id of a profile names its sockets on hosts: as for the
/// device, 64 random bits tell the profiles of one device apart.
pub const PROFILE_DIGITS: usize = 16;

/// The name of the socket of a profile on its host, for the device with
/// this id: the start of each ([`PROFILE_DIGITS`], [`DEVICE_DIGITS`]). The
/// whole id of the profile made the path too long for a Unix socket below
/// a home of more than 30 bytes (seen in the end-to-end run); now a home
/// of up to 46 bytes has room.
pub fn socket_name(profile: &str, device: &str) -> String {
    let profile: String = profile.chars().take(PROFILE_DIGITS).collect();
    let device: String = device.chars().take(DEVICE_DIGITS).collect();
    format!("hook-{profile}-{device}.sock")
}

/// The name the earlier build gave the socket of a profile, the same for
/// every device. Only a removal of the hooks with their directory takes it
/// away.
pub fn old_socket_name(profile: &str) -> String {
    format!("hook-{profile}.sock")
}

/// The part of the id of a device that names its sockets on hosts: the
/// first [`DEVICE_DIGITS`] of an id of lowercase hex digits, `None` for
/// anything else.
pub(crate) fn device_digits(device: &str) -> Option<String> {
    let start = device.get(..DEVICE_DIGITS)?;
    start
        .bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        .then(|| start.to_owned())
}

/// The program on the host that hands a line to the socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookSender {
    pub kind: HookSenderKind,
    /// Its absolute path on the host.
    pub path: String,
}

/// The program a command of Mimir's starts, read back from what stands
/// behind the script of its shell. Only by the name the probe of a host
/// looks for: another program there reports, checks and records nothing,
/// however whole the rest of the command is (finding M4 of the review of 26
/// December 2026).
pub(super) fn program_in(run: &str) -> Option<HookSender> {
    let (path, _) = run.split_once(' ')?;
    let kind = match path.rsplit('/').next()? {
        "perl" => HookSenderKind::Perl,
        "python3" => HookSenderKind::Python3,
        _ => return None,
    };
    plain_program_path(path).then(|| HookSender {
        kind,
        path: path.to_owned(),
    })
}

/// The commands of the handlers in the groups of an event with this
/// matcher that run as Mimir writes them: with nothing beside the command
/// but a timeout that leaves it time.
fn commands_of<'a>(
    hooks: &'a Value,
    event: &str,
    notice: Option<&'a str>,
) -> impl Iterator<Item = &'a str> {
    hooks
        .get(event)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(move |group| has_matcher(group, notice))
        .filter_map(|group| group.get("hooks").and_then(Value::as_array))
        .flatten()
        .filter(|handler| {
            handler.get("type").and_then(Value::as_str) == Some("command")
                && claude_hooks::is_plain_checking_handler(handler)
                && claude_hooks::gives_time(handler, RECOMMENDED_TIMEOUT)
        })
        .filter_map(|handler| handler.get("command").and_then(Value::as_str))
}

/// What the probe of a host printed (`perl <path>` or `python3 <path>`, one
/// line), if it names a sender by an absolute path of plain characters.
/// Anything else from a host is no sender.
pub fn parse_sender(told: &[u8]) -> Option<HookSender> {
    let text = std::str::from_utf8(told).ok()?;
    let line = text.strip_suffix('\n').unwrap_or(text);
    if line.contains('\n') {
        return None;
    }
    let (kind, path) = line.split_once(' ')?;
    let kind = match kind {
        "perl" => HookSenderKind::Perl,
        "python3" => HookSenderKind::Python3,
        _ => return None,
    };
    plain_program_path(path).then(|| HookSender {
        kind,
        path: path.to_owned(),
    })
}

/// An absolute path of at most [`MAX_SENDER_PATH`] bytes of ASCII letters,
/// digits and `/ . _ + -`: as one word of a shell it needs no quotes, and
/// it means nothing to one.
fn plain_program_path(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= MAX_SENDER_PATH
        && !path.contains("/../")
        && !path.ends_with("/..")
        && path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._+-".contains(&byte))
}

/// What the command of a hook on the host runs, as `/bin/sh -c` gets it,
/// with the event as `$1`, the kind of notice (or nothing) as `$2` and the
/// sender with its words after them.
///
/// Without a mark of 32 digits of `0-9a-f` or without a socket at
/// `MIMIR_HOOK_SOCKET` it throws the input of Claude Code away unread and
/// ends. Otherwise it starts the sender ([`PERL_SEND`], [`PYTHON_SEND`])
/// with the socket, the mark, the event and the kind of notice as its
/// words and the input of Claude Code as its input: the sender writes the
/// line, of fixed words and of the ids it finds in the input in a fixed
/// form, and of nothing else. It prints nothing and ends with 0 whatever
/// happens, also where an entry lost its words (`shift` would end a shell
/// with 2, which Claude Code reads as "block"). No single quote and no
/// exclamation mark, so that the script is one word in single quotes for
/// any shell.
///
/// It reports only to the instance it was set up by (its name is in `$0`,
/// [`crate::instance::Instance::hook_word`]): where the socket is in the
/// directory of another one, that one's own hook reports, and an event does
/// not arrive twice.
///
/// The name of the instance is taken into a variable before it stands in
/// the pattern: bash does not match a pattern with a quoted `${0#word}`
/// that is empty, so under a `/bin/sh` that is bash the script of 23
/// December 2026 took every socket of the default instance for another
/// instance's and sent nothing, with exit 0 (finding HT-H1 of the review of
/// 25 December 2026; `tests/host_commands_arrive.rs` runs every command
/// under every shell of the machine and waits for the line).
///
/// It sends only to a socket that is the login user's own, in a directory
/// that is (finding L2 of the audit of the hooks on hosts, 25 December
/// 2026): a socket somebody else put where the environment points gets
/// nothing. The forms of before are in
/// `tests/data/host_entry_forms.json`; an entry with one of them is still
/// Mimir's by its mark ([`mark`]), never "on".
const HOOK_SCRIPT: &str = r##"m=${MIMIR_PANE_MARK-}; s=${MIMIR_HOOK_SOCKET-}; i=${0#mimir-hook}; if [ $# -ge 3 ] && [ ${#m} -eq 32 ] && [ -z "$(printf %s "$m" | tr -d 0123456789abcdef)" ] && [ -S "$s" ] && [ -O "$s" ] && [ -O "${s%/*}" ]; then case "$s" in */.mimir-rs"$i"/*) ;; */.mimir-rs/*|*/.mimir-rs-*) s=;; esac; else s=; fi; if [ -n "$s" ]; then e=$1; n=$2; shift 2; "$@" "$s" "$m" "$e" "$n" >/dev/null 2>&1; else cat >/dev/null 2>&1; fi; exit 0"##;

/// [`HOOK_SCRIPT`] until 23 December 2026, before there were instances: it
/// reports to whichever Mimir the pane is of. An entry with it is still
/// Mimir's (a removal takes it, a setup replaces it), never "on".
const PREVIOUS_HOOK_SCRIPT: &str = r##"cat >/dev/null 2>&1; m=${MIMIR_PANE_MARK-}; s=${MIMIR_HOOK_SOCKET-}; [ ${#m} -eq 32 ] || exit 0; [ -z "$(printf %s "$m" | tr -d 0123456789abcdef)" ] || exit 0; [ -S "$s" ] || exit 0; e=$1; n=$2; shift 2; if [ -n "$n" ]; then l="{\"v\":1,\"mark\":\"$m\",\"event\":{\"hook_event_name\":\"$e\",\"notification_type\":\"$n\"}}"; else l="{\"v\":1,\"mark\":\"$m\",\"event\":{\"hook_event_name\":\"$e\"}}"; fi; printf "%s\n" "$l" | "$@" "$s" >/dev/null 2>&1; exit 0"##;

/// The most bytes of the input of Claude Code a sender reads to find the
/// ids of an event; a longer input is reported without ids.
pub const MAX_REPORT_INPUT: usize = 1_048_576;

/// The sender in perl, with the socket, the mark, the event and the kind
/// of notice (or nothing) as its words and the input of Claude Code as its
/// input (`docs/SPEC.md`, "Hooks über SSH", "Was den Host verlässt").
///
/// It sends one line to the socket and awaits one byte of answer:
///
/// ```text
/// {"v":1,"mark":"<mark>","event":{"hook_event_name":"<event>"[,"notification_type":"<kind>"]
///   [,"tool_use_id":"…"][,"agent_id":"…"][,"session_id":"…"][,"source":"…"]}}
/// ```
///
/// (one line, without the break shown here). The four last fields are
/// taken from the input where it is JSON of at most [`MAX_REPORT_INPUT`]
/// bytes, an object, and the field is a text of the fixed form:
/// `tool_use_id` and `agent_id` 1 to 64 of `A-Z a-z 0-9 _ -`, `session_id`
/// 1 to 64 of `A-Z a-z 0-9 -`, `source` 1 to 32 of `a-z _` and only for
/// `SessionStart`. A field of another form is left out, and nothing else
/// of the input is ever sent: no tool, no input of a tool, no path, no
/// prompt. The line is put together from these checked pieces, none of
/// which can hold a quote, so it needs no encoder.
///
/// The ids are an addition, the line is not: the input is read and parsed
/// (`JSON::PP`, a core module, loaded only then: a perl without it still
/// reports, without ids) within one second, and what is not there by then
/// (an input that does not end, a parse that takes too long, a module that
/// is missing) is reported without ids. Then one second for the socket.
/// The alarm is armed before any module is loaded (`BEGIN`); when it rings
/// the sender ends by itself, quietly. It never prints and always ends
/// with 0.
pub(crate) const PERL_SEND: &str = mimir_agents::claude::REPORT_PERL;

/// The same in Python, started isolated from the user's site and
/// variables (`-I`), with `json` loaded only when the input is parsed.
pub(crate) const PYTHON_SEND: &str = mimir_agents::claude::REPORT_PYTHON;

/// What the recording hook on a host runs: `/bin/sh` hands its words to the
/// reader, unless the pane is of another instance than the entry (as
/// [`HOOK_SCRIPT`] does: nothing is recorded twice), and unless the socket
/// or its directory is not the login user's own (finding L2 of the audit
/// of 25 December 2026: what an agent did, and at the level "prompts" what
/// was said, goes to nobody else's socket). Recording only watches; a
/// reader that does not start loses an entry and stops nothing.
const RECORD_SHELL: &str = r#"i=${0#mimir-record}; case "${MIMIR_HOOK_SOCKET-}" in */.mimir-rs"$i"/*) ;; */.mimir-rs/*|*/.mimir-rs-*) cat >/dev/null 2>&1; exit 0;; esac; s=${MIMIR_HOOK_SOCKET-}; if [ -n "$s" ]; then if [ -O "$s" ] && [ -O "${s%/*}" ]; then :; else cat >/dev/null 2>&1; exit 0; fi; fi; exec "$@""#;

/// What the recording hook ran until 23 December 2026, before there were
/// instances, and the checking hook until 22 December 2026: an entry of
/// this form is still Mimir's, never on.
const EXEC_SHELL: &str = r#"exec "$@""#;

/// The checking hook in Python (`docs/SPEC.md`, "Hooks prüfen
/// (PreToolUse)"), started isolated (`-I`) behind
/// [`crate::guard::CHECK_SHELL`], with what the agents of the host are as
/// its first argument (`personal` or `autonomous`, "Wenn Mimir fehlt") and
/// the directory of Mimir's sockets on the host as its second
/// ([`check_command`]). It
/// reads the event of Claude Code (at most 8 MiB), takes the tool and only
/// its judged fields (`crate::guard::judged_fields`), sends them with the
/// mark of the pane to the socket in `MIMIR_HOOK_SOCKET`, waits at most 2.5
/// seconds for the answer and prints exactly one line: `deny` or `ask` with
/// the reason as Claude Code reads it, or `none`. Input it cannot read or
/// that is too large and an answer that is not one of the fixed lines are
/// `ask`. Mimir is away only where nothing listens: the socket is not
/// there (`ENOENT`) or refuses (`ECONNREFUSED`). Then its tiny rule denies
/// SSH files and Mimir's directories as the core reads them (quotes,
/// backslashes and backslash-newlines, escapes, `$'…'`, variables, braces
/// and brace ranges, globs with classes and POSIX classes, extended globs;
/// `docs/SPEC.md`,
/// "Wenn Mimir fehlt"; `tests/data/guard_cases.json` and
/// `tests/data/ssh_file_forms.json` hold it to the core both ways), asks
/// where it cannot decide (`$`, a backtick), and otherwise asks on a
/// personal host and says `none` on an autonomous one. The rule is worked
/// out once, before Mimir is asked, so that no failure has to work it out.
/// Everything else an agent on the host could cause (a connection
/// taken and closed without an answer, no answer in time, a broken
/// connection, any other failed connect) is never "away": the tiny rule
/// denies, otherwise it asks, on every host (finding H1 of the review of
/// 22 December 2026). What the tiny rule denies is denied whatever the
/// socket answers, `none` included: a socket an agent put in Mimir's place
/// cannot switch it off (finding N2 of the fourth review). Without the
/// socket in its environment (a session outside a pane of Mimir, or an
/// agent that emptied the variable for the agent it starts) it looks in the
/// directory of its second argument, which the environment cannot change:
/// where a socket of Mimir's there takes a connection, Mimir is there and
/// the call merely lacks the way, which is never "away" (finding N3);
/// otherwise Mimir is away. Input it cannot read and any other exception
/// end as a failure too, so the tiny rule's deny stands there as well. It
/// never says `allow` and ends after
/// three seconds at the latest, counted from its very first statement: the
/// alarm is armed before any module is loaded (`_signal` is built into the
/// interpreter; `signal` would load `enum` first). An alarm before its
/// handler is installed ends it without output, which the shell around it
/// turns into "ask". No single quote and no exclamation mark:
/// one word in single quotes for any shell (its line breaks are part of the
/// word).
///
/// The order of the tiny rule (finding P6 of the fifth review): `o` is what
/// it says, and it begins as `undecided`, so that a rule that did not come
/// to its end (an alarm, an exception) asks and never says `none`. First a
/// scan for the names written out (`lt`: one pass, for a field of any
/// length) sets `deny`; only then comes the length limit, then the patterns
/// (`off`), each of whose readings takes one pass over a word (`pc`, `nm`,
/// `bg`) with no recursion. A pattern that can stand for `.ssh` without
/// naming it is `hidden_glob`, which asks by that rule. `None` alone means
/// that the rule has nothing against the call: only then does a `none` from
/// the socket, or of an autonomous host without Mimir, stand. Both scripts
/// have the same functions by the same names (`gp` is `gp_` in perl).
///
/// The line to Mimir begins in its newest form, with the permission mode the
/// event names (a word of [`mimir_judge::call::PERMISSION_MODES`], to be
/// shown and never decided by), and goes on to the older ones where the core
/// says that it does not read it.
pub(crate) const CHECK_PYTHON: &str = include_str!("remote_hooks/check.py");

/// The same in perl, which needs its core modules `IO::Socket::UNIX` and
/// `JSON::PP` (Debian keeps the latter out of `perl-base`; without it perl
/// ends with 2 before the first line, and the shell around it asks). Perl
/// loads what it `use`s while it compiles, so its alarm is armed in a
/// `BEGIN` block in front of them; an alarm before `$SIG{ALRM}` is set ends
/// it without output, which the shell turns into "ask".
pub(crate) const CHECK_PERL: &str = include_str!("remote_hooks/check.pl");

/// The name `$0` of the shell of the checking hook on a host. An instance
/// with a name carries it here, as in the names of the other two hooks: by
/// it an instance finds its own entries and leaves those of another alone.
fn check_name() -> String {
    crate::instance::current().hook_word("mimir-check")
}

/// What a command of Mimir's checking hook on a host starts with behind the
/// shell that asks ([`crate::guard::CHECK_SHELL`]): the entry of a setup
/// until 1 January 2027, whose question stands in the terminal of the pane.
/// Such an entry is still Mimir's (a removal takes it, the page says it is
/// old); a setup writes the one of [`todays_check_prefix`].
pub fn check_prefix() -> String {
    crate::guard::check_prefix(&check_name())
}

/// What every command of Mimir's checking hook on a host starts with today:
/// the shell of an entry that holds ([`crate::guard::hold_check_shell`];
/// `docs/SPEC.md`, "Mimir fragt im eigenen Fenster: halten statt fragen"),
/// under the same name. By it the checking entry is told from everything
/// else in the file, and from Mimir's reporting entries ([`command_prefix`]).
///
/// Where that shell cannot be made from the one that asks, it is the one
/// that asks: never one that holds with the deadline of one that asks.
pub fn todays_check_prefix() -> String {
    if !HOSTS_HOLD {
        return check_prefix();
    }
    crate::guard::hold_check_prefix(&check_name()).unwrap_or_else(check_prefix)
}

/// **The owner's decision, open** (`docs/SPEC.md`, "Wer am Socket antwortet",
/// point 4; `docs/BLOCKED.md`; finding H2 of the review of `w-ask`): whether
/// the checking hooks on SSH hosts hold their questions.
///
/// `false`: the entry of a host is, word for word, the one of before there
/// was holding. Its hook asks in the terminal, under the Enter rule, and no
/// host has to be set up anew. On a host nothing proves to the checker that
/// the process at the forwarded socket is the way to Mimir: any process of
/// that user can put its own socket there, and a yes from it would become
/// "allow". The scripts hold nothing either: they tell the core of the call
/// they ask about (a line that says `asks`), the same question stands in
/// Mimir's window, and the core presses the key in the terminal on an
/// answer it logged itself (`crate::core::terminal_key`).
///
/// This is the one place that says it.
pub const HOSTS_HOLD: bool = false;

/// What the checking hook on a host started with until 22 December 2026:
/// the checker straight behind `exec`, so that a checker that did not start
/// let the call go on. Such an entry is still Mimir's (a removal takes it,
/// the page says it is old), never "checking on".
pub fn old_check_prefix() -> String {
    format!("/bin/sh -c {} {} ", shell_word(EXEC_SHELL), check_name())
}

/// What the checking hook on a host started with behind the shell without
/// its deadline ([`crate::guard::PREVIOUS_CHECK_SHELL`]): a checker that
/// hung let the call go on once Claude Code killed it. Such an entry is
/// still Mimir's, never "checking on".
pub fn previous_check_prefix() -> String {
    crate::guard::previous_check_prefix(&check_name())
}

/// The directory of Mimir's sockets on a host with this home, as the
/// checking hook names it ([`check_command`]).
pub fn socket_directory(home: &str) -> String {
    join(home, &[&remote_directory()])
}

/// The command of the checking hook on a host with this checker (perl
/// with `JSON::PP`, or python3) for agents of this kind, with the
/// directory of Mimir's sockets on the host ([`socket_directory`]) as a
/// word of its own. The directory stands in the entry, not in the
/// environment, so that an agent that empties `MIMIR_HOOK_SOCKET` for the
/// agent it starts cannot make the hook believe Mimir is away while Mimir's
/// socket is there (finding N3 of the fourth review). It is the same for
/// every profile and device of the host's user, so the one file on the
/// host serves them all. `None` for a checker whose path is not plain, and
/// for a directory that is not absolute, holds a blank, a control
/// character, `:`, a quote or an exclamation mark, or is longer than a
/// checker's path may be.
///
/// With a bar list ([`HookMode::OnlyBar`]) that list is the last word
/// ([`mimir_judge::bar::to_word`]), so that it holds while Mimir is away; the
/// script then decides nothing but the bar and the files it always denies.
/// Without one the command is, to the byte, the one of before there were
/// lists.
pub fn check_command_with(
    checker: &HookSender,
    agents: HostAgents,
    directory: &str,
    bar: Option<&[Vec<String>]>,
) -> Option<String> {
    let command = check_command(checker, agents, directory)?;
    Some(match bar {
        // A list the word cannot hold whole makes no entry at all.
        Some(bar) => format!("{command} {}", shell_word(&mimir_judge::bar::to_word(bar)?)),
        None => command,
    })
}

/// [`check_command_with`] without a bar list.
pub fn check_command(checker: &HookSender, agents: HostAgents, directory: &str) -> Option<String> {
    check_command_behind(&todays_check_prefix(), checker, agents, directory)
}

/// The command of the checking hook on a host as a setup wrote it until 1
/// January 2027, behind the shell that asks ([`check_prefix`]): the same
/// checker with the same words, and Claude Code asks in the terminal. It is
/// what an entry of before says, and what every entry does outside of a
/// pane of Mimir; a setup writes [`check_command`].
pub fn asking_check_command(
    checker: &HookSender,
    agents: HostAgents,
    directory: &str,
) -> Option<String> {
    check_command_behind(&check_prefix(), checker, agents, directory)
}

/// [`asking_check_command`] with a bar list behind it, as
/// [`check_command_with`] has it.
pub fn asking_check_command_with(
    checker: &HookSender,
    agents: HostAgents,
    directory: &str,
    bar: Option<&[Vec<String>]>,
) -> Option<String> {
    let command = asking_check_command(checker, agents, directory)?;
    Some(match bar {
        Some(bar) => format!("{command} {}", shell_word(&mimir_judge::bar::to_word(bar)?)),
        None => command,
    })
}

/// The command of the checking hook behind this shell prefix.
fn check_command_behind(
    prefix: &str,
    checker: &HookSender,
    agents: HostAgents,
    directory: &str,
) -> Option<String> {
    if !plain_program_path(&checker.path) {
        return None;
    }
    let directory_fits = usable_in_forward(directory)
        && directory.len() <= MAX_SENDER_PATH
        && !directory.contains(['\'', '"', '!', '\\']);
    if !directory_fits {
        return None;
    }
    let run = match checker.kind {
        HookSenderKind::Perl => format!("{} -e {}", checker.path, shell_word(CHECK_PERL)),
        HookSenderKind::Python3 => {
            format!("{} -I -c {}", checker.path, shell_word(CHECK_PYTHON))
        }
    };
    Some(format!(
        "{prefix}{run} {} {}",
        agents.word(),
        shell_word(directory)
    ))
}

/// Whether a handler is Mimir's checking hook on a host, whatever checker
/// and kind of agents it names and whichever build wrote it: by its mark
/// ([`mark::kind_of`], finding M3 of the audit of 25 December 2026), and as
/// before by the texts this build knows
/// ([`crate::guard::former_check_prefixes`]).
pub fn is_mimirs_check(handler: &Value) -> bool {
    if mark::is_of(handler, mark::Kind::Check) {
        return true;
    }
    let starts: Vec<String> = [todays_check_prefix(), check_prefix(), old_check_prefix()]
        .into_iter()
        .chain(crate::guard::former_check_prefixes(&check_name()))
        .collect();
    handler.get("type").and_then(Value::as_str) == Some("command")
        && handler
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|command| starts.iter().any(|start| command.starts_with(start)))
}

/// Whether Mimir's checking hook is in the hooks of a host, in a group of
/// `PreToolUse` with the matcher of [`crate::guard::MATCHER`]: with this
/// checker, kind of agents and directory of sockets exactly and without a
/// bar list ([`is_checking_on_with`] for an entry with one), or without a
/// checker with any checker, kind, directory and list, but otherwise word
/// for word as [`check_command_with`] writes it today ([`is_whole_check`];
/// finding P14 of the fifth review: an entry that only began like it
/// counted); with nothing beside it that could take its word away
/// ([`claude_hooks::is_plain_checking_handler`]), and with a timeout that
/// gives the shell around the checker time to answer
/// ([`claude_hooks::gives_the_checker_time`]). An entry of an older form or
/// of an earlier script is not: a setup replaces it.
pub fn is_checking_on(hooks: &Value, checker: Option<(&HookSender, HostAgents, &str)>) -> bool {
    match checker {
        Some((checker, agents, directory)) => {
            is_checking_on_with(hooks, checker, agents, directory, None)
        }
        None => entry::sound_checks(hooks).into_iter().any(is_whole_check),
    }
}

/// [`is_checking_on`] for exactly the entry a setup writes for this mode:
/// `bar` is the bar list of a host whose hook decides nothing else, `None`
/// for the usual mode. Until 24 December 2026 an entry was only ever
/// compared with the command without a list, so a correct "only bar" entry
/// would have counted as "not on" (finding S4 of the second review of that
/// day).
pub fn is_checking_on_with(
    hooks: &Value,
    checker: &HookSender,
    agents: HostAgents,
    directory: &str,
    bar: Option<&[Vec<String>]>,
) -> bool {
    check_command_with(checker, agents, directory, bar)
        .is_some_and(|wanted| entry::sound_checks(hooks).contains(&wanted.as_str()))
}

/// Whether a command is one [`check_command_with`] writes today, for
/// whichever checker, kind of agents, directory and bar list it names
/// ([`entry::parts_of`]).
fn is_whole_check(command: &str) -> bool {
    entry::parts_of(command).is_some()
}

/// The hooks with Mimir's checking hook for this checker, kind of agents
/// and directory of sockets, once, in a group of its own at the end of
/// `PreToolUse`; any other checking hook of Mimir's goes first. Nothing
/// else changes.
pub fn add_checking(
    hooks: &Value,
    checker: &HookSender,
    agents: HostAgents,
    directory: &str,
) -> Result<Value, EditError> {
    add_checking_with(hooks, checker, agents, directory, None)
}

/// [`add_checking`] with the bar list of a host whose hook decides nothing
/// else ([`check_command_with`]).
pub fn add_checking_with(
    hooks: &Value,
    checker: &HookSender,
    agents: HostAgents,
    directory: &str,
    bar: Option<&[Vec<String>]>,
) -> Result<Value, EditError> {
    let command =
        check_command_with(checker, agents, directory, bar).ok_or(EditError::TargetEmpty)?;
    let mut new = remove_checking(hooks);
    if new.is_null() {
        new = Value::Object(Map::new());
    }
    new.as_object_mut()
        .ok_or(EditError::NotEditable)?
        .entry("PreToolUse".to_owned())
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or(EditError::NotEditable)?
        .push(json!({
            "matcher": crate::guard::MATCHER,
            "hooks": [claude_hooks::checking_handler(&command)],
        }));
    Ok(new)
}

/// The hooks without any checking hook of Mimir's, whatever checker it
/// names.
pub fn remove_checking(hooks: &Value) -> Value {
    claude_hooks::remove_handlers(hooks, is_mimirs_check)
}

/// The recording hook in Python ("Aufzeichnung der Agenten" in
/// `docs/SPEC.md`), started isolated (`-I`), with the level as its one
/// argument (`actions` or `prompts`). It reads the event of Claude Code (at
/// most 8 MiB) and sends one line `{"v":1,"mark":…,"record":{…}}` to the
/// socket in `MIMIR_HOOK_SOCKET`: the event (only those of the level), the
/// tool, what the call was about ([`crate::record::SUBJECT_FIELDS`], at most
/// 1024 characters), ids, `source`, `reason` and `duration_ms` where they
/// have the form the core takes, and only at `prompts` the prompt or the
/// last answer (at most 4096 characters). Never the output of a tool, the
/// environment or the content of a file. Without the socket and the mark it
/// sends nothing; it never prints, always ends with 0, within two seconds.
/// No single quote and no exclamation mark: one word in single quotes for
/// any shell.
pub(crate) const RECORD_PYTHON: &str = r#"import json, os, re, signal, socket, sys; sys.excepthook = lambda k, v, b: os._exit(0); signal.signal(signal.SIGALRM, lambda n, f: os._exit(0)); signal.alarm(2); p = os.environ.get("MIMIR_HOOK_SOCKET", ""); m = os.environ.get("MIMIR_PANE_MARK", ""); (p and re.fullmatch("[0-9a-f]{32}", m)) or os._exit(0); L = sys.argv[1:2] == ["prompts"]; S = {"Bash": "command", "Read": "file_path", "Edit": "file_path", "Write": "file_path", "MultiEdit": "file_path", "NotebookEdit": "notebook_path", "Glob": "pattern", "Grep": "pattern", "WebFetch": "url", "WebSearch": "query", "Task": "description", "Agent": "description"}; d = sys.stdin.buffer.read(8388609); len(d) <= 8388608 or os._exit(0); e = json.loads(d); type(e) is dict or os._exit(0); n = e.get("hook_event_name"); (n in ("SessionStart", "SessionEnd", "PostToolUse", "PostToolUseFailure", "PermissionRequest", "SubagentStart", "SubagentStop") or (L and n in ("UserPromptSubmit", "Stop"))) or os._exit(0); f = lambda v, x: v if type(v) is str and re.fullmatch(x, v) else None; s = lambda v, k: v[:k] if type(v) is str and v else None; r = {"event": n}; t = f(e.get("tool_name"), "[A-Za-z0-9_.-]{1,48}"); t and r.update(tool_name=t); i = e.get("tool_input"); v = s(i.get(S.get(t, "")), 1024) if type(i) is dict else None; v and r.update(subject=v); W = {"tool_use_id": "[A-Za-z0-9_-]{1,64}", "agent_id": "[A-Za-z0-9_-]{1,64}", "agent_type": "[A-Za-z0-9_.:-]{1,64}", "session_id": "[A-Za-z0-9-]{1,64}", "source": "[a-z_]{1,32}", "reason": "[a-z_]{1,32}"}; [r.update({k: e[k]}) for k in W if f(e.get(k), W[k])]; u = e.get("duration_ms"); type(u) is int and 0 <= u <= 1000000000000 and r.update(duration_ms=u); x = s(e.get("prompt") if n == "UserPromptSubmit" else e.get("last_assistant_message") if n in ("Stop", "SubagentStop") else None, 4096); L and x and r.update(text=x); l = (json.dumps({"v": 1, "mark": m, "record": r}, ensure_ascii=False) + "\n").encode(); len(l) <= 32768 or os._exit(0); c = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); c.settimeout(1.5); c.connect(p); c.sendall(l); c.shutdown(socket.SHUT_WR); c.recv(1)"#;

/// The same in perl, with its core modules `IO::Socket::UNIX` and
/// `JSON::PP`: the same checker as for the checking hook.
pub(crate) const RECORD_PERL: &str = r#"use IO::Socket::UNIX; use JSON::PP; $SIG{PIPE} = q{IGNORE}; $SIG{ALRM} = sub { exit 0 }; alarm 2; my $p = $ENV{MIMIR_HOOK_SOCKET} // q{}; my $m = $ENV{MIMIR_PANE_MARK} // q{}; exit 0 unless length $p and $m =~ /\A[0-9a-f]{32}\z/; my $L = (($ARGV[0] // q{}) eq q{prompts}); my %S = (Bash => q{command}, Read => q{file_path}, Edit => q{file_path}, Write => q{file_path}, MultiEdit => q{file_path}, NotebookEdit => q{notebook_path}, Glob => q{pattern}, Grep => q{pattern}, WebFetch => q{url}, WebSearch => q{query}, Task => q{description}, Agent => q{description}); my %W = (tool_use_id => qr/\A[A-Za-z0-9_-]{1,64}\z/, agent_id => qr/\A[A-Za-z0-9_-]{1,64}\z/, agent_type => qr/\A[A-Za-z0-9_.:-]{1,64}\z/, session_id => qr/\A[A-Za-z0-9-]{1,64}\z/, source => qr/\A[a-z_]{1,32}\z/, reason => qr/\A[a-z_]{1,32}\z/); my %A = map { $_ => 1 } qw(SessionStart SessionEnd PostToolUse PostToolUseFailure PermissionRequest SubagentStart SubagentStop); my %P = map { $_ => 1 } qw(UserPromptSubmit Stop); eval { binmode STDIN; my $in = q{}; while (length($in) <= 8388608) { my $got = read(STDIN, $in, 65536, length $in); last unless $got; } exit 0 if length($in) > 8388608; my $e = JSON::PP->new->utf8->decode($in); exit 0 unless ref($e) eq q{HASH}; my $n = $e->{hook_event_name}; exit 0 unless defined $n and not ref $n and ($A{$n} or ($L and $P{$n})); my $s = sub { my ($v, $k) = @_; (defined $v and not ref $v and length $v) ? substr($v, 0, $k) : undef }; my %r = (event => $n); my $t = $e->{tool_name}; if (defined $t and not ref $t and $t =~ /\A[A-Za-z0-9_.-]{1,48}\z/) { $r{tool_name} = $t; my $i = $e->{tool_input}; if (exists $S{$t} and ref($i) eq q{HASH}) { my $v = $s->($i->{$S{$t}}, 1024); $r{subject} = $v if defined $v; } } for my $k (keys %W) { my $v = $e->{$k}; $r{$k} = $v if defined $v and not ref $v and $v =~ $W{$k}; } my $u = $e->{duration_ms}; $r{duration_ms} = 0 + $u if defined $u and not ref $u and $u =~ /\A[0-9]{1,13}\z/ and $u <= 1000000000000; if ($L) { my $x = $n eq q{UserPromptSubmit} ? $e->{prompt} : ($n eq q{Stop} or $n eq q{SubagentStop}) ? $e->{last_assistant_message} : undef; $x = $s->($x, 4096); $r{text} = $x if defined $x; } my $l = JSON::PP->new->utf8->canonical->encode({v => 1, mark => $m, record => \%r}) . qq{\n}; exit 0 if length($l) > 32768; my $c = IO::Socket::UNIX->new(Peer => $p, Timeout => 1) or exit 0; print {$c} $l; shutdown($c, 1); my $b; sysread($c, $b, 1); 1; }; exit 0;"#;

/// What every command of Mimir's recording hook on a host starts with, as
/// [`check_prefix`] for the checking one.
pub fn record_prefix() -> String {
    format!("/bin/sh -c {} {} ", shell_word(RECORD_SHELL), record_name())
}

/// What it started with before there were instances ([`EXEC_SHELL`]).
fn previous_record_prefix() -> String {
    format!("/bin/sh -c {} {} ", shell_word(EXEC_SHELL), record_name())
}

/// The name `$0` of its shell, with that of the instance.
fn record_name() -> String {
    crate::instance::current().hook_word("mimir-record")
}

/// Whether a handler is a command that begins so.
fn begins_with(handler: &Value, prefix: &str) -> bool {
    handler.get("type").and_then(Value::as_str) == Some("command")
        && handler
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|command| command.starts_with(prefix))
}

/// The command of the recording hook on a host with this reader (perl with
/// `JSON::PP`, or python3) at this level. `None` at `RecordLevel::Off` and
/// for a reader whose path is not plain.
pub fn record_command(reader: &HookSender, level: RecordLevel) -> Option<String> {
    if level == RecordLevel::Off || !plain_program_path(&reader.path) {
        return None;
    }
    let run = match reader.kind {
        HookSenderKind::Perl => format!(
            "{} -e {} {}",
            reader.path,
            shell_word(RECORD_PERL),
            level.word()
        ),
        HookSenderKind::Python3 => format!(
            "{} -I -c {} {}",
            reader.path,
            shell_word(RECORD_PYTHON),
            level.word()
        ),
    };
    Some(format!("{}{run}", record_prefix()))
}

/// Whether a handler is this instance's recording hook on a host, whatever
/// reader and level it names and whichever build wrote it ([`mark`]).
pub fn is_mimirs_record(handler: &Value) -> bool {
    mark::is_of(handler, mark::Kind::Record)
        || begins_with(handler, &record_prefix())
        || begins_with(handler, &previous_record_prefix())
}

/// The level of Mimir's recording hook in the hooks of a host: the level
/// its commands name, if every event of that level has one in a group for
/// everything; `None` if there is none or it is not whole.
pub fn recorded_level(hooks: &Value) -> Option<RecordLevel> {
    recorded_by(hooks).map(|(level, _)| level)
}

/// [`recorded_level`] with the readers that record at that level: each
/// stands in a whole command of today at every event of it.
pub(super) fn recorded_by(hooks: &Value) -> Option<(RecordLevel, Vec<HookSender>)> {
    [RecordLevel::Prompts, RecordLevel::Actions]
        .into_iter()
        .find_map(|level| {
            let mut everywhere: Option<Vec<HookSender>> = None;
            for event in crate::record::events_for(level) {
                let here: Vec<HookSender> = commands_of(hooks, event, None)
                    .filter_map(|command| reader_in(command, level))
                    .collect();
                everywhere = Some(match everywhere {
                    None => here,
                    Some(mut all) => {
                        all.retain(|reader| here.contains(reader));
                        all
                    }
                });
            }
            everywhere
                .filter(|readers| !readers.is_empty())
                .map(|readers| (level, readers))
        })
}

/// The reader of a command that is word for word what [`record_command`]
/// writes for it at this level.
fn reader_in(command: &str, level: RecordLevel) -> Option<HookSender> {
    let reader = program_in(command.strip_prefix(&record_prefix())?)?;
    (record_command(&reader, level).as_deref() == Some(command)).then_some(reader)
}

/// Whether a command is a recording hook of today, whatever its reader and
/// its level.
fn is_whole_record(command: &str) -> bool {
    [RecordLevel::Prompts, RecordLevel::Actions]
        .into_iter()
        .any(|level| reader_in(command, level).is_some())
}

/// The hooks with Mimir's recording hook for this reader at this level:
/// every recording entry of Mimir's goes first, then each event of the
/// level gets one in a group of its own at the end. At `RecordLevel::Off`
/// only the old ones go. Nothing else changes.
pub fn add_recording(
    hooks: &Value,
    reader: &HookSender,
    level: RecordLevel,
) -> Result<Value, EditError> {
    let mut new = remove_recording(hooks);
    if level == RecordLevel::Off {
        return Ok(new);
    }
    let command = record_command(reader, level).ok_or(EditError::TargetEmpty)?;
    if new.is_null() {
        new = Value::Object(Map::new());
    }
    for event in crate::record::events_for(level) {
        new.as_object_mut()
            .ok_or(EditError::NotEditable)?
            .entry(event.to_owned())
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
            .ok_or(EditError::NotEditable)?
            .push(json!({
                "hooks": [{
                    "type": "command",
                    "command": command,
                    "timeout": RECOMMENDED_TIMEOUT,
                }],
            }));
    }
    Ok(new)
}

/// The hooks without any recording hook of Mimir's.
pub fn remove_recording(hooks: &Value) -> Value {
    claude_hooks::remove_handlers(hooks, is_mimirs_record)
}

/// What every command of Mimir's hooks on a host starts with: by it
/// Mimir's entries are told from everything else in the file.
pub fn command_prefix() -> String {
    format!("/bin/sh -c {} {} ", shell_word(HOOK_SCRIPT), hook_name())
}

/// What they started with before there were instances
/// ([`PREVIOUS_HOOK_SCRIPT`]).
fn previous_command_prefix() -> String {
    format!(
        "/bin/sh -c {} {} ",
        shell_word(PREVIOUS_HOOK_SCRIPT),
        hook_name()
    )
}

/// The name `$0` of their shell, with that of the instance.
fn hook_name() -> String {
    crate::instance::current().hook_word("mimir-hook")
}

/// The start of the command for one event, whatever the sender.
fn event_prefix(event: &str, notice: Option<&str>) -> String {
    format!(
        "{}{} {} ",
        command_prefix(),
        shell_word(event),
        shell_word(notice.unwrap_or(""))
    )
}

/// The command of the hook of one event on a host, with the kind of notice
/// for `Notification`. `None` for an event Mimir does not take, a kind of
/// notice it does not know, a kind on another event, or a sender whose
/// path is not plain.
pub fn hook_command(sender: &HookSender, event: &str, notice: Option<&str>) -> Option<String> {
    HookEventName::from_name(event)?;
    if let Some(kind) = notice {
        if event != HookEventName::Notification.name() || !NOTICE_KINDS.contains(&kind) {
            return None;
        }
    }
    if !plain_program_path(&sender.path) {
        return None;
    }
    let send = match sender.kind {
        HookSenderKind::Perl => format!("{} -e {}", sender.path, shell_word(PERL_SEND)),
        HookSenderKind::Python3 => {
            format!("{} -I -c {}", sender.path, shell_word(PYTHON_SEND))
        }
    };
    Some(format!("{}{send}", event_prefix(event, notice)))
}

/// Mimir's entries for a host: every event of the local recommendation
/// once without a matcher, and `Notification` once for each kind of
/// notice, with the kind as its matcher.
pub fn recommended_entries() -> Vec<(&'static str, Option<&'static str>)> {
    let mut entries = Vec::new();
    for event in claude_hooks::RECOMMENDED_EVENTS {
        if event == HookEventName::Notification.name() {
            entries.extend(NOTICE_KINDS.iter().map(|kind| (event, Some(*kind))));
        } else {
            entries.push((event, None));
        }
    }
    entries
}

/// Whether a handler is one of this instance's reporting hooks on a host,
/// whichever build wrote it: a command with Mimir's mark ([`mark`]), or one
/// that starts with [`command_prefix`] or as it did before.
pub fn is_mimirs(handler: &Value) -> bool {
    mark::is_of(handler, mark::Kind::Report)
        || begins_with(handler, &command_prefix())
        || begins_with(handler, &previous_command_prefix())
}

/// Whether a group has exactly this matcher; `None` is a group for
/// everything of its event (no matcher, an empty one, or `*`).
fn has_matcher(group: &Value, notice: Option<&str>) -> bool {
    match (group.get("matcher"), notice) {
        (None, None) => true,
        (Some(Value::String(matcher)), None) => matcher.is_empty() || matcher == "*",
        (Some(Value::String(matcher)), Some(kind)) => matcher == kind,
        _ => false,
    }
}

/// Whether Mimir's hook for this event (and kind of notice) is in the
/// hooks: with this sender exactly, or without a sender with any of those
/// Mimir starts.
pub fn is_on(
    hooks: &Value,
    sender: Option<&HookSender>,
    event: &str,
    notice: Option<&str>,
) -> bool {
    let there = senders_of(hooks, event, notice);
    match sender {
        Some(sender) => there.contains(sender),
        None => !there.is_empty(),
    }
}

/// The senders of Mimir's hooks for this event (and kind of notice): each
/// read back from a command that is word for word what [`hook_command`]
/// writes for it.
pub(super) fn senders_of(hooks: &Value, event: &str, notice: Option<&str>) -> Vec<HookSender> {
    commands_of(hooks, event, notice)
        .filter_map(|command| sender_in(command, event, notice))
        .collect()
}

fn sender_in(command: &str, event: &str, notice: Option<&str>) -> Option<HookSender> {
    let sender = program_in(command.strip_prefix(&event_prefix(event, notice))?)?;
    (hook_command(&sender, event, notice).as_deref() == Some(command)).then_some(sender)
}

/// Whether a command is a reporting hook of today, whatever its sender and
/// its event.
fn is_whole_report(command: &str) -> bool {
    recommended_entries()
        .into_iter()
        .any(|(event, notice)| sender_in(command, event, notice).is_some())
}

/// Each of Mimir's entries for a host and whether it is in the hooks.
pub fn entries(hooks: &Value, sender: Option<&HookSender>) -> Vec<HostHookEntry> {
    recommended_entries()
        .into_iter()
        .map(|(event, notice)| HostHookEntry {
            event: event.to_owned(),
            matcher: notice.map(str::to_owned),
            on: is_on(hooks, sender, event, notice),
        })
        .collect()
}

/// The hooks with Mimir's entries for a host: first every entry of Mimir's
/// that is there goes (an older sender, say), then each one comes in a
/// group of its own at the end of its event. Nothing else changes.
pub fn add_recommended(hooks: &Value, sender: &HookSender) -> Result<Value, EditError> {
    let mut new = remove_recommended(hooks);
    if new.is_null() {
        new = Value::Object(Map::new());
    }
    for (event, notice) in recommended_entries() {
        let command = hook_command(sender, event, notice).ok_or(EditError::TargetEmpty)?;
        let handler = json!({
            "type": "command",
            "command": command,
            "timeout": RECOMMENDED_TIMEOUT,
        });
        let mut group = Map::new();
        if let Some(kind) = notice {
            group.insert("matcher".to_owned(), Value::from(kind));
        }
        group.insert("hooks".to_owned(), Value::Array(vec![handler]));
        new.as_object_mut()
            .ok_or(EditError::NotEditable)?
            .entry(event.to_owned())
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
            .ok_or(EditError::NotEditable)?
            .push(Value::Object(group));
    }
    Ok(new)
}

/// The hooks without any of Mimir's entries for a host, whatever sender
/// they name. A group goes only if Mimir's handlers were all it had, an
/// event only if such groups were all it had.
pub fn remove_recommended(hooks: &Value) -> Value {
    claude_hooks::remove_handlers(hooks, is_mimirs)
}

/// What a host said of one file: what stands there and, for a file that is
/// read, its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostFile {
    /// Nothing there.
    Missing,
    /// A regular file of the login user.
    Regular(Vec<u8>),
    /// A regular file of another user.
    Foreign(Vec<u8>),
    /// A regular file of the login user that others can change, itself or
    /// through a directory above it (`crate::only_mine`): which place, and
    /// how the host knows.
    Open(Vec<u8>, mimir_proto::OpenPlace),
    /// A link to a regular file.
    Link(Vec<u8>),
    /// A link to nothing or to no regular file.
    LinkOther,
    /// `~/.claude` itself is a link; the file is not looked at.
    DirectoryLink,
    /// A directory, a pipe or anything else that is no regular file.
    Other,
    /// Larger than [`claude_hooks::MAX_FILE_BYTES`].
    TooLarge,
    /// The host would not let it be read.
    Unreadable,
}

impl HostFile {
    fn bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Regular(bytes)
            | Self::Foreign(bytes)
            | Self::Open(bytes, _)
            | Self::Link(bytes) => Some(bytes),
            _ => None,
        }
    }
}

/// What the host said of the settings of Claude Code: its home, whether
/// Claude Code is there, the file and its backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostSettings {
    /// The home of the login user on the host, an absolute path of text.
    pub home: String,
    pub claude_found: bool,
    pub file: HostFile,
    pub backup: HostFile,
}

impl HostSettings {
    /// Where the file is on the host.
    pub fn path(&self) -> String {
        join(&self.home, &[CLAUDE_DIRECTORY, SETTINGS_FILE])
    }
}

/// A path below a home, with one slash between each part.
pub(crate) fn join(home: &str, names: &[&str]) -> String {
    let mut path = home.trim_end_matches('/').to_owned();
    for name in names {
        path.push('/');
        path.push_str(name);
    }
    path
}

/// What the script that reads the settings on a host printed: the home,
/// `claude yes` or `claude no`, then for the file and its backup a line
/// `<file|backup> <kind> <length>` and that many bytes. `None` for anything
/// else: what a host says is data and is not taken in part.
pub fn parse_settings(told: &[u8]) -> Option<HostSettings> {
    let mut rest = told;
    let home = crate::host::directory_text(next_line(&mut rest)?)?;
    let claude_found = match next_line(&mut rest)? {
        b"claude yes" => true,
        b"claude no" => false,
        _ => return None,
    };
    let mut files = Vec::with_capacity(2);
    for name in ["file", "backup"] {
        let header = std::str::from_utf8(next_line(&mut rest)?).ok()?;
        let mut words = header.split(' ');
        let (said, kind, length) = (words.next()?, words.next()?, words.next()?);
        if said != name || words.next().is_some() {
            return None;
        }
        if length.is_empty() || !length.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let length: usize = length.parse().ok()?;
        if length as u64 > claude_hooks::MAX_FILE_BYTES || rest.len() < length {
            return None;
        }
        let (bytes, after) = rest.split_at(length);
        rest = after;
        let bytes = bytes.to_vec();
        let file = match (kind, length) {
            ("missing", 0) => HostFile::Missing,
            ("file", _) => HostFile::Regular(bytes),
            ("foreign", _) => HostFile::Foreign(bytes),
            (open, _) if open.starts_with("open-") => {
                HostFile::Open(bytes, crate::only_mine::place_of_kind(open)?)
            }
            ("link", _) => HostFile::Link(bytes),
            ("link-other", 0) => HostFile::LinkOther,
            ("dirlink", 0) => HostFile::DirectoryLink,
            ("other" | "file-other", 0) => HostFile::Other,
            ("large", 0) => HostFile::TooLarge,
            ("unreadable", 0) => HostFile::Unreadable,
            _ => return None,
        };
        files.push(file);
    }
    if !rest.is_empty() {
        return None;
    }
    let backup = files.pop()?;
    let file = files.pop()?;
    Some(HostSettings {
        home,
        claude_found,
        file,
        backup,
    })
}

/// The bytes up to the next line break, and the rest behind it.
fn next_line<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let whole: &'a [u8] = rest;
    let end = whole.iter().position(|byte| *byte == b'\n')?;
    *rest = &whole[end + 1..];
    Some(&whole[..end])
}

/// What a file is as a settings file: why it is not written, why it is no
/// settings file, and its object.
struct Judged {
    read_only: Option<HostFileReadOnly>,
    problem: Option<HostFileProblem>,
    object: Option<Map<String, Value>>,
}

impl HostFile {
    /// Whether the file says that no hook of it runs
    /// ([`mimir_agents::Adapter::hooks_switched_off`]).
    fn switches_hooks_off(&self) -> bool {
        self.bytes()
            .is_some_and(|bytes| mimir_agents::adapter(AGENT).hooks_switched_off(bytes))
    }
}

fn judge(file: &HostFile) -> Judged {
    let read_only = match file {
        HostFile::Link(_) | HostFile::LinkOther | HostFile::DirectoryLink => {
            Some(HostFileReadOnly::Link)
        }
        HostFile::Foreign(_) => Some(HostFileReadOnly::Foreign),
        HostFile::Open(_, place) => Some(HostFileReadOnly::OpenToOthers(*place)),
        _ => None,
    };
    let (problem, object) = match file {
        HostFile::Missing | HostFile::DirectoryLink => (None, None),
        HostFile::LinkOther | HostFile::Other => (Some(HostFileProblem::NotRegularFile), None),
        HostFile::TooLarge => (Some(HostFileProblem::TooLarge), None),
        HostFile::Unreadable => (Some(HostFileProblem::Unreadable), None),
        HostFile::Regular(bytes)
        | HostFile::Foreign(bytes)
        | HostFile::Open(bytes, _)
        | HostFile::Link(bytes) => match serde_json::from_slice::<Value>(bytes) {
            Ok(Value::Object(object)) => (None, Some(object)),
            Ok(_) => (Some(HostFileProblem::NotObject), None),
            Err(_) => (Some(HostFileProblem::NotJson), None),
        },
    };
    Judged {
        read_only,
        problem,
        object,
    }
}

/// The hooks of an object, `Null` for none.
fn hooks_of(object: Option<&Map<String, Value>>) -> Value {
    object
        .and_then(|object| object.get("hooks"))
        .cloned()
        .unwrap_or(Value::Null)
}

/// A member of an object, `Null` for none.
fn member_of(object: Option<&Map<String, Value>>, key: &str) -> Value {
    object
        .and_then(|object| object.get(key))
        .cloned()
        .unwrap_or(Value::Null)
}

/// Whether these bytes are a settings file with a checking entry of
/// Mimir's: its rules for permissions may be in it then.
fn checks_already(file: &[u8]) -> bool {
    match serde_json::from_slice::<Value>(file) {
        Ok(Value::Object(object)) => {
            let hooks = hooks_of(Some(&object));
            remove_checking(&hooks) != hooks
        }
        _ => false,
    }
}

/// The hooks as JSON to be shown, `None` for none.
fn shown(hooks: &Value) -> Option<String> {
    (!hooks.is_null()).then(|| serde_json::to_string_pretty(hooks).unwrap_or_default())
}

/// The settings file of a host as the window shows it.
pub fn settings_file(
    profile: &str,
    settings: &HostSettings,
    sender: Option<&HookSender>,
) -> HostSettingsFile {
    let judged = judge(&settings.file);
    let hooks = hooks_of(judged.object.as_ref());
    HostSettingsFile {
        profile: profile.to_owned(),
        path: settings.path(),
        exists: !matches!(settings.file, HostFile::Missing),
        problem: judged.problem,
        read_only: judged.read_only,
        hooks: shown(&hooks),
        entries: if sender.is_some() {
            entries(&hooks, sender)
        } else {
            Vec::new()
        },
        claude_found: settings.claude_found,
    }
}

/// Why a plan cannot be made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    #[error("the settings file on the host is a link, another user's or open to others: Mimir does not write it")]
    ReadOnly(HostFileReadOnly),
    #[error("the settings file on the host is no settings file Mimir writes")]
    Invalid(HostFileProblem),
    #[error("the host has neither perl with IO::Socket::UNIX nor python3: there is nothing that could send")]
    NoSender,
    #[error("the host has neither perl with JSON::PP nor python3: there is nothing that could check; switch \"check as well\" off in the profile to report only")]
    NoChecker,
    #[error("the hooks in the settings file on the host do not have the documented shape")]
    NotEditable,
    #[error("Mimir does not understand the file well enough to change only its hooks")]
    Ambiguous,
    #[error("the home directory on the host holds a blank, a quote or another character a shell reads: the checking hook cannot name the directory of Mimir's sockets in it; switch \"check as well\" off in the profile to report only")]
    HomeUnusable,
    #[error("the bar list of the profile, with everything that was sealed of it, has more rules than a hook entry holds: confirm the list or take the change back on the page \"AI\" first")]
    BarNotWhole,
}

impl PlanError {
    /// The code the window has words for.
    pub fn code(&self) -> mimir_proto::ErrorCode {
        use mimir_proto::ErrorCode;
        match self {
            Self::ReadOnly(HostFileReadOnly::Link) => ErrorCode::HostSettingsLink,
            Self::ReadOnly(HostFileReadOnly::Foreign) => ErrorCode::HostSettingsForeign,
            Self::ReadOnly(HostFileReadOnly::OpenToOthers(_)) => ErrorCode::HostSettingsOpen,
            Self::Invalid(_) | Self::NotEditable | Self::Ambiguous => {
                ErrorCode::HostSettingsNotPlain
            }
            Self::NoSender => ErrorCode::HostNoSender,
            Self::NoChecker => ErrorCode::HostNoChecker,
            Self::HomeUnusable => ErrorCode::HostHomeUnusable,
            Self::BarNotWhole => ErrorCode::HostBarNotWhole,
        }
    }
}

/// A plan with what it writes: the bytes it was made from (to be found on
/// the host again before anything is written) and the bytes to write,
/// `None` for no file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub plan: HostHooksPlan,
    pub before: Seen,
    pub after: Option<Vec<u8>>,
    /// What a removal takes away on the host beside the settings file,
    /// read from the inventory the plan shows ([`inventory::for_removal`]);
    /// `None` for a setup and where the host was not asked.
    pub clear: Option<inventory::Clear>,
    /// What becomes of Mimir's note about the rules once the file is
    /// written ([`RulesMark`]).
    pub mark: MarkWrite,
}

/// Exactly what a setup or a removal of Mimir's hooks writes into the
/// settings file of a host, read just now. `token` names the plan.
///
/// A setup puts Mimir's entries ([`add_recommended`]) into the member
/// `hooks` and leaves every other byte as it is; a file that is not there
/// is made with nothing but them.
///
/// A removal takes exactly Mimir's entries out ([`remove_recommended`]).
/// What it writes is, in this order:
///
/// 1. the backup beside the file, byte for byte, if it is exactly the file
///    as it is to be (the backup the setup left of the file before it);
/// 2. no file, if Mimir's entries were all the file held and the file is
///    the one Mimir makes for them (there was none before the setup);
/// 3. the file with only its member `hooks` changed, taken out if nothing
///    is left in it.
///
/// So a file that had no member `hooks`, or was not there, is as it was
/// before the setup, if nothing else changed meanwhile.
pub fn plan(
    profile: &str,
    token: &str,
    change: HostHooksChange,
    settings: &HostSettings,
    sender: Option<&HookSender>,
) -> Result<Planned, PlanError> {
    plan_checked(profile, token, change, settings, sender, Checking::Off)
}

/// Whether a setup also checks (`docs/SPEC.md`, "Hooks prüfen
/// (PreToolUse)").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checking<'a> {
    /// Only reporting: a checking entry of Mimir's and the rules for
    /// permissions that came with it go.
    Off,
    /// Also checking, with this checker on the host, for agents of this
    /// kind.
    With(&'a HookSender, HostAgents),
    /// The same, deciding nothing but this bar list
    /// ([`mimir_proto::ssh::HookMode::OnlyBar`]).
    OnlyBar(&'a HookSender, HostAgents, &'a [Vec<String>]),
    /// Checking is wanted, but the host has no checker.
    NoChecker,
}

/// [`plan`] with checking: a setup puts Mimir's checking entry and the
/// rules of `permissions.deny` ([`crate::guard::DENY_RULES`]) into the
/// file as well, or takes them out when checking is off; a removal always
/// takes out everything of Mimir's. The rules for permissions go only
/// together with Mimir's checking entry, so that rules the user wrote
/// before are not taken out with a setup that never checked.
pub fn plan_checked(
    profile: &str,
    token: &str,
    change: HostHooksChange,
    settings: &HostSettings,
    sender: Option<&HookSender>,
    checking: Checking<'_>,
) -> Result<Planned, PlanError> {
    plan_recorded(
        profile,
        token,
        change,
        settings,
        sender,
        checking,
        Recording::Off,
    )
}

/// Whether a setup also records what the agents do ("Aufzeichnung der
/// Agenten").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recording<'a> {
    /// No record: a recording entry of Mimir's goes.
    Off,
    /// At this level, with this reader on the host (the checker: perl with
    /// `JSON::PP`, or python3).
    With(&'a HookSender, RecordLevel),
    /// The record is wanted, but the host has no reader: the setup goes on
    /// without it, and the plan says so.
    NoReader,
}

/// [`plan_checked`] with the record of the agents: a setup puts Mimir's
/// recording entries for the level into the file as well (and takes out
/// those of another level), or takes them out when the record is off or
/// cannot be; a removal takes out everything of Mimir's, the recording
/// entries too. Unlike a missing checker, a missing reader does not stop
/// the setup: the record is on by default, and reporting must still be
/// possible on such a host.
pub fn plan_recorded(
    profile: &str,
    token: &str,
    change: HostHooksChange,
    settings: &HostSettings,
    sender: Option<&HookSender>,
    checking: Checking<'_>,
    recording: Recording<'_>,
) -> Result<Planned, PlanError> {
    plan_marked(
        profile,
        token,
        change,
        settings,
        sender,
        checking,
        recording,
        RulesMark::None,
    )
}

/// What Mimir noted beside the settings file of a host when it added its
/// rules of `permissions.deny`: which of them stood there already
/// (`settings.json.mimir-rules`, one number, [`crate::guard::rules_listed`];
/// finding HT-M4 of the review of 25 December 2026). The backup only knows
/// the file from before the first setup; a rule the user added later, and a
/// file Mimir made that Claude Code rewrote since, are told by this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RulesMark {
    /// The host has none: a setup of before, or one that never checked.
    /// The backup says what it can.
    None,
    /// These rules were the user's when Mimir added its own.
    Listed(u16),
    /// There is one and it cannot be read, or the host did not say: nobody
    /// knows whose the rules are, and none is taken.
    NotKnown,
}

/// What a plan does with the note of [`RulesMark`] once the file is
/// written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkWrite {
    /// Nothing.
    Leave,
    /// The plan adds Mimir's rules where they were not: these stood there
    /// before.
    Set(u16),
    /// The plan takes Mimir's rules out: the note has done its work.
    Remove,
}

/// [`plan_recorded`] with what Mimir noted on the host about the rules of
/// `permissions.deny` ([`RulesMark`]).
#[allow(clippy::too_many_arguments)]
pub fn plan_marked(
    profile: &str,
    token: &str,
    change: HostHooksChange,
    settings: &HostSettings,
    sender: Option<&HookSender>,
    checking: Checking<'_>,
    recording: Recording<'_>,
    mark: RulesMark,
) -> Result<Planned, PlanError> {
    let judged = judge(&settings.file);
    if let Some(read_only) = judged.read_only {
        return Err(PlanError::ReadOnly(read_only));
    }
    if let Some(problem) = judged.problem {
        return Err(PlanError::Invalid(problem));
    }
    let before_hooks = hooks_of(judged.object.as_ref());
    let before_permissions = member_of(judged.object.as_ref(), claude_hooks::PERMISSIONS);
    // Whether Mimir's checking entry is there now: only then do its rules
    // for permissions go.
    let checked_before = remove_checking(&before_hooks) != before_hooks;
    let bytes = settings.file.bytes();
    // Whose the rules are that equal Mimir's (finding M1 of the audit of
    // 25 December 2026): the backup is the file from before Mimir, and a
    // rule that stands in it was the user's. Only a backup nobody else can
    // have written is believed. Without one, there was no file before only
    // where the file is still the one Mimir makes for its entries alone.
    // Mimir's rules come only with its checking entry, so every backup
    // without one is from before them, also one that has Mimir's reporting
    // entries (a write over a file Mimir made leaves that file as the
    // backup). One with a checking entry says nothing of the user's rules.
    // What Mimir noted when it added the rules goes before all of that
    // (finding HT-M4 of the review of 25 December 2026): it knows a rule
    // the user added after the first setup, and a file Mimir made that was
    // rewritten since. A note that cannot be read knows nothing.
    let rules_before = match &settings.backup {
        _ if mark != RulesMark::None => match mark {
            RulesMark::Listed(bits) => crate::guard::RulesBefore::Listed(bits),
            _ => crate::guard::RulesBefore::NotKnown,
        },
        HostFile::Regular(backup) if !checks_already(backup) => {
            crate::guard::RulesBefore::File(backup)
        }
        HostFile::Regular(_) | HostFile::Missing
            if bytes.is_some_and(|bytes| {
                claude_hooks::fresh_with(&before_hooks, &before_permissions).as_deref()
                    == Some(bytes)
            }) =>
        {
            crate::guard::RulesBefore::NoFile
        }
        _ => crate::guard::RulesBefore::NotKnown,
    };
    // With a note on the host the rules it does not name are Mimir's
    // whatever became of the checking entry (finding HT-L7: an agent that
    // took the entry out left sixteen rules nobody named).
    let rules_known = checked_before || mark != RulesMark::None;
    let rules_out = if rules_known {
        crate::guard::remove_own_deny_rules(&before_permissions, rules_before)
    } else {
        crate::guard::RulesWithout {
            permissions: before_permissions.clone(),
            kept: Vec::new(),
            why: None,
        }
    };
    // Whether this plan takes Mimir's rules out: only then does it say
    // which of them stay.
    let takes_rules = match (change, checking) {
        (HostHooksChange::Remove, _) | (HostHooksChange::SetUp, Checking::Off) => rules_known,
        _ => false,
    };
    // The note: set where this plan adds Mimir's rules and none is there
    // yet (what stands in the file now is the user's), taken away with the
    // rules. A setup over rules Mimir added before leaves it as it is.
    let mark_write = match (change, checking) {
        (HostHooksChange::SetUp, Checking::With(..) | Checking::OnlyBar(..)) => {
            if mark == RulesMark::None && !checked_before {
                MarkWrite::Set(crate::guard::rules_listed(&before_permissions))
            } else {
                MarkWrite::Leave
            }
        }
        (HostHooksChange::SetUp, Checking::NoChecker) => MarkWrite::Leave,
        _ if mark != RulesMark::None => MarkWrite::Remove,
        _ => MarkWrite::Leave,
    };
    let (after_hooks, after_permissions, after, file_after) = match change {
        HostHooksChange::SetUp => {
            let sender = sender.ok_or(PlanError::NoSender)?;
            let reporting =
                add_recommended(&before_hooks, sender).map_err(|_| PlanError::NotEditable)?;
            let (new, permissions) = match checking {
                Checking::Off => (remove_checking(&reporting), rules_out.permissions.clone()),
                Checking::With(checker, agents) | Checking::OnlyBar(checker, agents, _) => (
                    {
                        let bar = match checking {
                            Checking::OnlyBar(_, _, bar) => Some(bar),
                            _ => None,
                        };
                        if bar.is_some_and(|bar| mimir_judge::bar::to_word(bar).is_none()) {
                            return Err(PlanError::BarNotWhole);
                        }
                        let directory = socket_directory(&settings.home);
                        if check_command(checker, agents, &directory).is_none()
                            && plain_program_path(&checker.path)
                        {
                            return Err(PlanError::HomeUnusable);
                        }
                        add_checking_with(&reporting, checker, agents, &directory, bar)
                            .map_err(|_| PlanError::NotEditable)?
                    },
                    crate::guard::add_deny_rules(&before_permissions)
                        .map_err(|_| PlanError::NotEditable)?,
                ),
                Checking::NoChecker => return Err(PlanError::NoChecker),
            };
            let new = match recording {
                Recording::With(reader, level) => {
                    add_recording(&new, reader, level).map_err(|_| PlanError::NotEditable)?
                }
                Recording::Off | Recording::NoReader => remove_recording(&new),
            };
            if claude_hooks::has_errors(&claude_hooks::validate(&new)) {
                return Err(PlanError::NotEditable);
            }
            let written = match bytes {
                Some(bytes) => {
                    claude_hooks::replace_hooks_and_permissions(bytes, &new, &permissions)
                        .map_err(|_| PlanError::Ambiguous)?
                }
                None => claude_hooks::fresh_with(&new, &permissions),
            };
            match written {
                Some(written) => (new, permissions, Some(written), HostFileAfter::Written),
                None => (new, permissions, None, HostFileAfter::Unchanged),
            }
        }
        HostHooksChange::Remove => {
            let new = remove_recording(&remove_checking(&remove_recommended(&before_hooks)));
            let permissions = rules_out.permissions.clone();
            let changed = new != before_hooks || permissions != before_permissions;
            match (bytes, &judged.object) {
                (Some(bytes), Some(object)) if changed => {
                    let mut expected = object.clone();
                    for (key, value) in [("hooks", &new), (claude_hooks::PERMISSIONS, &permissions)]
                    {
                        if claude_hooks::is_empty(value) {
                            expected.remove(key);
                        } else {
                            expected.insert(key.to_owned(), value.clone());
                        }
                    }
                    let restored = settings.backup.bytes().filter(|backup| {
                        matches!(
                            serde_json::from_slice::<Value>(backup),
                            Ok(Value::Object(ref old)) if *old == expected
                        )
                    });
                    if let Some(backup) = restored {
                        (
                            new,
                            permissions,
                            Some(backup.to_vec()),
                            HostFileAfter::Restored,
                        )
                    } else if expected.is_empty()
                        && claude_hooks::fresh_with(&before_hooks, &before_permissions).as_deref()
                            == Some(bytes)
                    {
                        (Value::Null, Value::Null, None, HostFileAfter::Removed)
                    } else {
                        match claude_hooks::replace_hooks_and_permissions(bytes, &new, &permissions)
                            .map_err(|_| PlanError::Ambiguous)?
                        {
                            Some(written) => {
                                (new, permissions, Some(written), HostFileAfter::Written)
                            }
                            None => (new, permissions, None, HostFileAfter::Unchanged),
                        }
                    }
                }
                // Nothing of Mimir's is there, or there is no file.
                _ => (
                    before_hooks.clone(),
                    before_permissions.clone(),
                    None,
                    HostFileAfter::Unchanged,
                ),
            }
        }
    };
    let empty_as_null = |value: Value| {
        if claude_hooks::is_empty(&value) {
            Value::Null
        } else {
            value
        }
    };
    let after_hooks = empty_as_null(after_hooks);
    let after_permissions = empty_as_null(after_permissions);
    Ok(Planned {
        plan: HostHooksPlan {
            profile: profile.to_owned(),
            token: token.to_owned(),
            change,
            path: settings.path(),
            socket_directory: socket_directory(&settings.home),
            hooks_before: shown(&before_hooks),
            hooks_after: shown(&after_hooks),
            file_after,
            // "Only bar" checks as well: the same hook and the same deny
            // rules are written (finding S4; the row was missing for it).
            checking: matches!(
                (change, checking),
                (
                    HostHooksChange::SetUp,
                    Checking::With(..) | Checking::OnlyBar(..)
                )
            ),
            checking_mode: match (change, checking) {
                (HostHooksChange::SetUp, Checking::With(..)) => Some(HookMode::AskAtDangers),
                (HostHooksChange::SetUp, Checking::OnlyBar(..)) => Some(HookMode::OnlyBar),
                _ => None,
            },
            bar_rules: match (change, checking) {
                (HostHooksChange::SetUp, Checking::OnlyBar(_, _, bar)) => {
                    Some(entry::rules_written(bar))
                }
                _ => None,
            },
            permissions_before: shown(&before_permissions),
            permissions_after: shown(&after_permissions),
            recording: match (change, recording) {
                (HostHooksChange::SetUp, Recording::With(_, level))
                    if level != RecordLevel::Off =>
                {
                    Some(level)
                }
                _ => None,
            },
            recording_impossible: change == HostHooksChange::SetUp
                && recording == Recording::NoReader,
            kept_rules: rules_out
                .why
                .filter(|_| takes_rules)
                .map(|why| mimir_proto::KeptRules {
                    rules: rules_out
                        .kept
                        .iter()
                        .map(|rule| (*rule).to_owned())
                        .collect(),
                    why: match why {
                        crate::guard::RulesKeptWhy::YoursBefore => {
                            mimir_proto::KeptRulesWhy::YoursBefore
                        }
                        crate::guard::RulesKeptWhy::NotKnown => mimir_proto::KeptRulesWhy::NotKnown,
                    },
                }),
            // Filled in by the core for a removal, from the host as it
            // stands ([`inventory`]).
            inventory: None,
        },
        before: match bytes {
            Some(bytes) => Seen::bytes_of(bytes.to_vec()),
            None => Seen::missing(),
        },
        after,
        clear: None,
        mark: mark_write,
    })
}

/// What a socket of this machine for the hooks of SSH hosts needs: the way
/// into the core, the log of hook events, the private directory the
/// sockets are made in (that of `hook.sock`), and the start of the id of
/// this device ([`device_digits`]), which names its sockets on the hosts.
/// Without the id of the device there is none: no forward.
#[derive(Clone)]
pub(crate) struct HookServing {
    pub(crate) link: CoreLink,
    pub(crate) log: Arc<AuditLog>,
    pub(crate) directory: PathBuf,
    pub(crate) device: String,
    /// The place of the entries of the run, with the user's own dangerous
    /// patterns for the checking hook: the place, not a store or none, so
    /// that a checker made from it knows a place that cannot be used
    /// (`crate::data_place`).
    pub(crate) place: crate::data_place::DataPlace,
    /// Which hosts decide nothing but their bar list, shared by every
    /// connection of this run: a host that is connected anew while the vault
    /// is locked keeps the mode its profile had under its seal in this run
    /// (finding S11 of the second review of 24 December 2026; before, each
    /// connection began with nothing known).
    pub(crate) modes: Arc<crate::bar_sets::Modes>,
}

impl HookServing {
    /// The store, where the place is open: for what reads an entry of a
    /// host and has nothing to read otherwise.
    pub(crate) fn store(&self) -> Option<Arc<crate::store::Store>> {
        match &self.place {
            crate::data_place::DataPlace::Open(store) => Some(Arc::clone(store)),
            crate::data_place::DataPlace::NoPlace(_)
            | crate::data_place::DataPlace::Unusable(_) => None,
        }
    }
}

/// The socket of this machine that the forwarded socket of one connection
/// to a host leads to. Its lines are for panes of that host's profile only.
/// Dropping it ends serving and removes the socket.
pub(crate) struct RemoteHookServer {
    path: PathBuf,
    socket: (u64, u64),
    task: tokio::task::JoinHandle<()>,
    dropped: Arc<AtomicU64>,
    ids: Arc<line_ids::LineIds>,
}

impl std::fmt::Debug for RemoteHookServer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RemoteHookServer")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl RemoteHookServer {
    /// Binds a new socket for a connection of `profile` and serves it. Only
    /// in a directory of this user that is closed to everyone else, the
    /// socket for its owner alone; nothing that is there is replaced.
    pub(crate) fn bind(serving: &HookServing, profile: &str) -> Result<Self, HostHooksProblem> {
        let me = rustix::process::getuid().as_raw();
        // Made with the first connection; one that is there stays as it is
        // and is looked at below. Not its parent: without that there is no
        // server for hooks.
        let _ = std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&serving.directory);
        let around =
            std::fs::metadata(&serving.directory).map_err(|_| HostHooksProblem::NoHookServer)?;
        if !around.is_dir() || around.uid() != me || around.mode() & 0o077 != 0 {
            return Err(HostHooksProblem::NoHookServer);
        }
        let random = crate::store::Store::new_id().map_err(|_| HostHooksProblem::NoHookServer)?;
        let start: String = profile.chars().take(8).collect();
        let path = serving
            .directory
            .join(format!("hook-{start}-{}.sock", &random[..12]));
        let text = path.to_str().ok_or(HostHooksProblem::PathUnusable)?;
        if text.len() > MAX_SOCKET_PATH || !usable_in_forward(text) {
            return Err(HostHooksProblem::PathUnusable);
        }
        if path.symlink_metadata().is_ok() {
            return Err(HostHooksProblem::PathUnusable);
        }
        let listener = std::os::unix::net::UnixListener::bind(&path)
            .map_err(|_| HostHooksProblem::NoHookServer)?;
        let made = match std::fs::symlink_metadata(&path) {
            Ok(made) if made.file_type().is_socket() && made.uid() == me => made,
            _ => return Err(HostHooksProblem::NoHookServer),
        };
        let socket = (made.dev(), made.ino());
        let ready = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .and_then(|()| listener.set_nonblocking(true))
            .ok()
            .and_then(|()| UnixListener::from_std(listener).ok());
        let Some(listener) = ready else {
            remove_socket(&path, socket);
            return Err(HostHooksProblem::NoHookServer);
        };
        let dropped = Arc::new(AtomicU64::new(0));
        let ids = Arc::new(line_ids::LineIds::default());
        let checker = hook_server::Checker::of(&serving.place).sharing(Arc::clone(&serving.modes));
        checker.begins_for(profile);
        let shared = Arc::new(Shared {
            link: serving.link.clone(),
            log: Arc::clone(&serving.log),
            profile: profile.to_owned(),
            dropped: Arc::clone(&dropped),
            ids: Arc::clone(&ids),
            checker,
            rates: std::sync::Mutex::new(limits::Rates::default()),
            marks: std::sync::Mutex::new(limits::Marks::default()),
            event_slots: Arc::new(Semaphore::new(limits::EVENT_SLOTS)),
            check_slots: Arc::new(Semaphore::new(limits::CHECK_SLOTS)),
        });
        let task = tokio::spawn(serve(listener, shared));
        Ok(Self {
            path,
            socket,
            task,
            dropped,
            ids,
        })
    }

    /// Where the socket is on this machine.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// How many lines were dropped by the limits so far.
    pub(crate) fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// How many lines of events came so far, with a session and without
    /// ([`line_ids`]): a host from which only lines without one come
    /// reports without ids.
    pub(crate) fn lines(&self) -> mimir_proto::HostLines {
        self.ids.told()
    }
}

impl Drop for RemoteHookServer {
    fn drop(&mut self) {
        self.task.abort();
        remove_socket(&self.path, self.socket);
    }
}

/// Whether a path can stand in `ssh -R <remote>:<local>`: no colon, no
/// blank, no control character, nothing `ssh` takes apart.
pub(crate) fn usable_in_forward(path: &str) -> bool {
    let taken_apart =
        |character: char| character == ':' || character.is_whitespace() || character.is_control();
    path.starts_with('/') && !path.chars().any(taken_apart)
}

/// What the connections of one socket share.
struct Shared {
    link: CoreLink,
    log: Arc<AuditLog>,
    profile: String,
    dropped: Arc<AtomicU64>,
    /// Whether the lines of events name a session ([`line_ids`]).
    ids: Arc<line_ids::LineIds>,
    /// Judges the checks of the checking hook of this host.
    checker: hook_server::Checker,
    /// The lines of each pane in the running second.
    rates: std::sync::Mutex<limits::Rates>,
    /// Which pane each mark names, as the core said it not long ago.
    marks: std::sync::Mutex<limits::Marks>,
    /// The places of the lines that are worked on at once: events and the
    /// record, and the checks for themselves.
    event_slots: Arc<Semaphore>,
    check_slots: Arc<Semaphore>,
}

impl Shared {
    /// A line was lost to a limit: counted for the host, and told to the
    /// core for the pane it was for (`None`: it was not read, or named no
    /// pane of this host).
    /// The core hears of it at most once a second per pane, with the
    /// number since ([`limits::Rates::lost`]).
    async fn lost(&self, pane: Option<PaneId>) {
        self.dropped.fetch_add(1, Ordering::Relaxed);
        let tell = self
            .rates
            .lock()
            .ok()
            .and_then(|mut rates| rates.lost(pane, Instant::now()));
        if let Some(lines) = tell {
            self.link.lost_remote(&self.profile, pane, lines).await;
        }
    }

    /// Tells the core of a line that did not reach it for another reason than
    /// a limit (`hook_server::Found`), and is back once the core has that in
    /// its queue. As seldom as of the others.
    async fn unheard(&self, lost: Option<Loss>) {
        let pane = match lost {
            None => return,
            Some(Loss::Of(pane)) => Some(pane),
            Some(Loss::OfAny) => None,
        };
        let tell = self
            .rates
            .lock()
            .ok()
            .and_then(|mut rates| rates.lost(pane, Instant::now()));
        if let Some(lines) = tell {
            self.link.lost_remote(&self.profile, pane, lines).await;
        }
    }

    /// The pane of this host with exactly this mark. A mark no pane has is
    /// nobody's: an agent in a session no pane shows sends such lines with
    /// every call.
    async fn find(&self, mark: PaneMark) -> Found {
        let pane = self.link.remote_pane(&self.profile, mark).await;
        pane.map_or(Found::Nobody, Found::Pane)
    }

    /// The pane of this host a mark names: as the core said it not long
    /// ago, or asked of the core now ([`limits::Marks::look`]: a mark of
    /// a real pane always, another within the room for lookups). `Err` if
    /// there is no room to ask.
    async fn pane_of(&self, mark: &PaneMark) -> Result<Option<PaneId>, ()> {
        let now = Instant::now();
        let known = self
            .marks
            .lock()
            .map(|mut marks| marks.look(mark.as_str(), now))
            .unwrap_or(limits::Known::NoRoom);
        match known {
            limits::Known::Now(pane) => return Ok(pane),
            limits::Known::NoRoom => return Err(()),
            limits::Known::Ask | limits::Known::AskAgain => {}
        }
        let pane = self.link.remote_pane(&self.profile, mark.clone()).await;
        if let Ok(mut marks) = self.marks.lock() {
            marks.put(mark.as_str(), pane, now);
        }
        Ok(pane)
    }
}

/// Counts the lines of one second.
struct Rate {
    since: Instant,
    taken: u32,
    /// Whether the log was told about a drop in this second.
    told: bool,
}

impl Rate {
    /// Whether one more may be taken now.
    fn take(&mut self, now: Instant) -> bool {
        if now.duration_since(self.since) >= Duration::from_secs(1) {
            *self = Rate {
                since: now,
                taken: 0,
                told: false,
            };
        }
        if self.taken >= MAX_EVENTS_PER_SECOND {
            return false;
        }
        self.taken += 1;
        true
    }
}

/// Serves one forwarded socket until it is dropped.
async fn serve(listener: UnixListener, shared: Arc<Shared>) {
    let me = rustix::process::getuid().as_raw();
    // The connections that are read or wait for their place.
    let free = Arc::new(Semaphore::new(limits::HELD_CONNECTIONS));
    // The rate at the door, before anything is read or asked of the core.
    let mut door = limits::Door::default();
    // Only to tell the log of a drop once a second.
    let mut rate = Rate {
        since: Instant::now(),
        taken: 0,
        told: false,
    };
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            Some(_) = connections.join_next() => {}
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else {
                    tokio::time::sleep(hook_server::ACCEPT_PAUSE).await;
                    continue;
                };
                // The way here is the master of the connection, a process
                // of this user. Nobody else is listened to.
                if stream.peer_cred().ok().map(|peer| peer.uid()) != Some(me) {
                    continue;
                }
                let admitted = door.take(Instant::now());
                let slot = admitted
                    .then(|| Arc::clone(&free).try_acquire_owned().ok())
                    .flatten();
                let Some(slot) = slot else {
                    // Beyond the limit the connection is answered `ask
                    // rate` unread, counted, and the log hears of it once
                    // a second. Whose line it was is not known: every
                    // pane of the host may have lost one, and the core
                    // hears that once a second as well.
                    hook_server::turn_away(&stream);
                    drop(stream);
                    shared.dropped.fetch_add(1, Ordering::Relaxed);
                    // A new second forgets that the log was told.
                    let _ = rate.take(Instant::now());
                    if !rate.told {
                        rate.told = true;
                        let shared = Arc::clone(&shared);
                        tokio::spawn(async move {
                            shared.link.lost_remote(&shared.profile, None, 1).await;
                            hook_server::record(
                                &shared.log,
                                hooks::INVALID_WORD,
                                None,
                                Some(RefusalCode::Busy),
                                Some(shared.profile.as_str()),
                            )
                            .await;
                        });
                    }
                    continue;
                };
                connections.spawn(connection(stream, Arc::clone(&shared), slot));
            }
        }
    }
}

/// One hook, from its line to its answer.
async fn connection(mut stream: UnixStream, shared: Arc<Shared>, slot: OwnedSemaphorePermit) {
    let line = timeout(
        hook_server::READ_PATIENCE,
        hook_server::read_line(&mut stream),
    )
    .await
    .unwrap_or(Line::Nothing);
    match line {
        Line::Nothing => {
            shared.unheard(Some(Loss::OfAny)).await;
            return;
        }
        Line::Invalid => {
            hook_server::record(
                &shared.log,
                hooks::INVALID_WORD,
                None,
                Some(RefusalCode::Protocol),
                Some(shared.profile.as_str()),
            )
            .await;
            shared.unheard(Some(Loss::OfAny)).await;
        }
        Line::Complete(line) => {
            // The limits, by pane and by kind ([`limits`]). A line beyond
            // them is lost for its pane; a check among them is answered
            // `ask rate`, never left without a word.
            let kind = limits::kind_of(&line);
            let pane = match limits::mark_in(&line) {
                Some(mark) => match shared.pane_of(&mark).await {
                    Ok(pane) => pane,
                    // No room to ask whose line it is: lost, for no pane.
                    Err(()) => {
                        hook_server::turn_away(&stream);
                        shared.lost(None).await;
                        return;
                    }
                },
                None => None,
            };
            let in_rate = kind == limits::LineKind::Check
                || shared
                    .rates
                    .lock()
                    .map(|mut rates| rates.take(pane, Instant::now()))
                    .unwrap_or(false);
            let slots = match kind {
                limits::LineKind::Check => &shared.check_slots,
                limits::LineKind::Other => &shared.event_slots,
            };
            let place = if in_rate {
                timeout(limits::QUEUE_PATIENCE, Arc::clone(slots).acquire_owned())
                    .await
                    .ok()
                    .and_then(Result::ok)
            } else {
                None
            };
            let Some(place) = place else {
                hook_server::turn_away(&stream);
                shared.lost(pane).await;
                return;
            };
            // A call that is held (`hook_server::hold`): for the pane of
            // this host with exactly the mark it names, answered once
            // somebody who may has said yes or no. Until then it holds none
            // of the places of this socket.
            let mut places = Some((slot, place));
            let of_this_host = Arc::clone(&shared);
            let find_pane = |mark: PaneMark| async move { of_this_host.find(mark).await };
            let serving = hook_server::hold::Serving {
                checker: &shared.checker,
                profile: Some(shared.profile.as_str()),
                log: &shared.log,
                core: &shared.link,
                patience: hook_server::hold::PATIENCE,
            };
            // The hooks of hosts hold nothing ([`HOSTS_HOLD`]): they tell of
            // the call they ask about in the terminal, and the same question
            // goes into the window. A line from a host that asks for a yes
            // is refused there (`hook_server::hold::serve`).
            let held =
                hook_server::hold::serve(&line, &mut stream, find_pane, &serving, &mut places)
                    .await;
            if held {
                return;
            }
            // A check is answered with its verdict instead of the one
            // byte; its pane is the pane of this host with exactly the
            // mark it names, as for an event.
            let of_this_host = Arc::clone(&shared);
            let find_pane = |mark: PaneMark| async move { of_this_host.find(mark).await };
            let checked = hook_server::answer_check(
                &line,
                find_pane,
                &shared.checker,
                Some(shared.profile.as_str()),
                &shared.log,
                &shared.link,
            )
            .await;
            if let Some(Answered { verdict, lost }) = checked {
                shared.unheard(lost).await;
                let answer = verdict.map(|verdict| verdict.host_answer_line());
                let answer = answer.unwrap_or_default();
                let _ = timeout(
                    hook_server::WRITE_PATIENCE,
                    stream.write_all(answer.as_bytes()),
                )
                .await;
                return;
            }
            // A line of the record: for the pane of this host with exactly
            // the mark it names, as for an event.
            let of_this_host = Arc::clone(&shared);
            let find_pane = |mark: PaneMark| async move { of_this_host.find(mark).await };
            let recorded = hook_server::take_record(
                &line,
                find_pane,
                crate::record::RecordSite::Host(shared.profile.clone()),
                &shared.log,
                &shared.link,
            )
            .await;
            let lost = match recorded {
                Recorded::No => take(&line, &shared).await,
                Recorded::Yes { lost } => lost,
            };
            shared.unheard(lost).await;
        }
    }
    let _ = timeout(
        hook_server::WRITE_PATIENCE,
        stream.write_all(hook_server::ACK),
    )
    .await;
}

/// What the core makes of a line of a host: the pane of that host with
/// exactly that mark, the entry in the log, and the event for the core. Gives
/// back what of it did not reach the core.
async fn take(line: &[u8], shared: &Shared) -> Option<Loss> {
    let read = hooks::parse_line(line);
    // Counted before the core decides whether it takes the line: whether
    // the host sends ids is a fact about its entries, not about this
    // build (finding AI-1 of the re-review of 25 December 2026).
    if let Some((_, event)) = &read {
        shared.ids.saw(event.session.is_some());
    }
    let parsed = read.filter(|(_, event)| event.fits_host_command);
    let Some((mark, event)) = parsed else {
        hook_server::record(
            &shared.log,
            hooks::INVALID_WORD,
            None,
            Some(RefusalCode::Protocol),
            Some(shared.profile.as_str()),
        )
        .await;
        return Some(Loss::OfAny);
    };
    let at_ms = hook_server::now_ms();
    let found = shared.find(mark.clone()).await;
    let pane = found.pane();
    let refusal = pane.is_none().then_some(RefusalCode::UnknownPane);
    let word = hooks::audit_word(&event);
    let profile = Some(shared.profile.as_str());
    if !hook_server::record(&shared.log, word, pane, refusal, profile).await {
        return found.loss_if_dropped(true);
    }
    if let Some(pane) = pane {
        shared
            .link
            .deliver_remote(&shared.profile, pane, mark, event, at_ms)
            .await;
    }
    found.loss()
}

#[cfg(test)]
mod report_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// The directory of the sockets below the home of [`settings`].
    const DIRECTORY: &str = "/home/dev/.mimir-rs";

    fn perl() -> HookSender {
        HookSender {
            kind: HookSenderKind::Perl,
            path: "/usr/bin/perl".to_owned(),
        }
    }

    fn python() -> HookSender {
        HookSender {
            kind: HookSenderKind::Python3,
            path: "/usr/local/bin/python3".to_owned(),
        }
    }

    #[test]
    fn a_sender_is_named_by_its_kind_and_a_plain_absolute_path() {
        assert_eq!(parse_sender(b"perl /usr/bin/perl\n"), Some(perl()));
        assert_eq!(
            parse_sender(b"python3 /usr/local/bin/python3"),
            Some(python())
        );
        for told in [
            &b""[..],
            b"\n",
            b"perl\n",
            b"perl perl\n",
            b"ruby /usr/bin/ruby\n",
            b"perl /usr/bin/perl\nperl /bin/perl\n",
            b"perl /usr/bin/my perl\n",
            b"perl /usr/bin/perl;rm\n",
            b"perl /usr/bin/$(x)\n",
            b"perl /usr/bin/'perl'\n",
            b"perl /usr/../bin/perl\n",
            b"perl /usr/bin/\xff\n",
            b"perl  /usr/bin/perl\n",
        ] {
            assert_eq!(parse_sender(told), None, "{told:?}");
        }
        let long = format!("perl /{}\n", "a".repeat(MAX_SENDER_PATH));
        assert_eq!(parse_sender(long.as_bytes()), None);
    }

    #[test]
    fn the_command_is_fixed_words_in_quotes_that_always_ends_with_0() {
        let command = hook_command(&perl(), "Stop", None).unwrap();
        // One script in single quotes, run by /bin/sh whatever the shell
        // of the user is, with the event and an empty kind as its words.
        let prefix = command_prefix();
        assert!(command.starts_with(&prefix), "{command}");
        assert!(
            prefix.starts_with("/bin/sh -c 'm=${MIMIR_PANE_MARK-}; "),
            "{prefix}"
        );
        assert!(command.starts_with(&format!("{prefix}Stop '' /usr/bin/perl -e '")));
        // The script itself holds no single quote and no exclamation mark,
        // so the one word it is cannot end early in any shell.
        assert!(!HOOK_SCRIPT.contains('\''));
        assert!(!HOOK_SCRIPT.contains('!'));
        // It ends with 0, says nothing, and asks for a mark and a socket;
        // what is not for it, it reads away.
        assert!(HOOK_SCRIPT.ends_with("else cat >/dev/null 2>&1; fi; exit 0"));
        assert!(HOOK_SCRIPT.contains("[ ${#m} -eq 32 ] && "));
        assert!(HOOK_SCRIPT.contains("[ -S \"$s\" ] && "));
        // The sender gets the socket, the mark and the fixed words, and
        // the input of Claude Code; the line is the sender's
        // (`report_tests`), the script writes none.
        assert!(HOOK_SCRIPT.contains(r#""$@" "$s" "$m" "$e" "$n" >/dev/null 2>&1; "#));
        assert!(!HOOK_SCRIPT.contains("hook_event_name"));
        // Two seconds at most in either sender.
        assert!(PERL_SEND.contains("alarm 2"));
        assert!(PYTHON_SEND.contains("signal.alarm(2)"));

        let notice = hook_command(&python(), "Notification", Some("permission_prompt")).unwrap();
        assert!(notice.starts_with(&format!(
            "{prefix}Notification permission_prompt /usr/local/bin/python3 -I -c '"
        )));
        // The sender's program is quoted as one word as well.
        let quoted_send = shell_word(PYTHON_SEND);
        assert!(notice.ends_with(&quoted_send), "{notice}");
    }

    #[test]
    fn only_events_and_kinds_mimir_knows_get_a_command() {
        assert_eq!(hook_command(&perl(), "Bogus", None), None);
        assert_eq!(hook_command(&perl(), "stop", None), None);
        assert_eq!(
            hook_command(&perl(), "Notification", Some("auth_success")),
            None
        );
        assert_eq!(hook_command(&perl(), "Stop", Some("idle_prompt")), None);
        assert_eq!(
            hook_command(&perl(), "Notification", Some("a' ; rm -rf ~ ; '")),
            None
        );
        let odd = HookSender {
            kind: HookSenderKind::Perl,
            path: "/usr/bin/perl; rm -rf ~".to_owned(),
        };
        assert_eq!(hook_command(&odd, "Stop", None), None);
        // Every recommended entry has one.
        for (event, notice) in recommended_entries() {
            assert!(hook_command(&perl(), event, notice).is_some(), "{event}");
        }
    }

    #[test]
    fn every_local_event_once_and_each_kind_of_notice_once() {
        let entries = recommended_entries();
        let mut expected: Vec<(&str, Option<&str>)> = claude_hooks::RECOMMENDED_EVENTS
            .into_iter()
            .filter(|event| *event != "Notification")
            .map(|event| (event, None))
            .collect();
        expected.extend(NOTICE_KINDS.map(|kind| ("Notification", Some(kind))));
        let mut sorted = entries.clone();
        sorted.sort_unstable();
        expected.sort_unstable();
        assert_eq!(sorted, expected);
    }

    #[test]
    fn mimirs_entries_go_in_and_out_and_nothing_else_moves() {
        let foreign = json!({
            "Stop": [{"hooks": [{"type": "command", "command": "notify-send done"}]}],
            "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "guard"}]}],
        });
        let added = add_recommended(&foreign, &perl()).unwrap();
        for entry in entries(&added, Some(&perl())) {
            assert!(entry.on, "{entry:?}");
        }
        // With another sender the same entries are not Mimir's of today,
        // but are still told as Mimir's.
        assert!(entries(&added, Some(&python()))
            .iter()
            .all(|entry| !entry.on));
        assert!(entries(&added, None).iter().all(|entry| entry.on));
        // The foreign groups are first in their events and unchanged.
        assert_eq!(added["Stop"][0], foreign["Stop"][0]);
        assert_eq!(added["PreToolUse"][0], foreign["PreToolUse"][0]);
        assert_eq!(remove_recommended(&added), foreign);
        // Set up twice: still once each.
        let twice = add_recommended(&added, &perl()).unwrap();
        assert_eq!(twice, added);
        // Another sender replaces Mimir's entries, it does not add more.
        let other = add_recommended(&added, &python()).unwrap();
        assert_eq!(remove_recommended(&other), foreign);
        assert_eq!(
            other["Stop"].as_array().unwrap().len(),
            foreign["Stop"].as_array().unwrap().len() + 1
        );
        // Without hooks before, none after.
        let alone = add_recommended(&Value::Null, &perl()).unwrap();
        assert!(claude_hooks::is_empty(&remove_recommended(&alone)));
        // The local hook is not Mimir's on a host.
        let local =
            json!({"Stop": [{"hooks": [{"type": "command", "command": "/opt/mimir/mimir-hook"}]}]});
        assert_eq!(remove_recommended(&local), local);
    }

    fn settings(file: HostFile, backup: HostFile) -> HostSettings {
        HostSettings {
            home: "/home/dev".to_owned(),
            claude_found: true,
            file,
            backup,
        }
    }

    /// Writes a plan as the host would carry it out and reads the file
    /// back as the next plan sees it: the file after, and the backup.
    fn carried(before: &HostSettings, planned: &Planned) -> HostSettings {
        let file = match (planned.plan.file_after, &planned.after) {
            (HostFileAfter::Unchanged, _) => before.file.clone(),
            (HostFileAfter::Removed, _) => HostFile::Missing,
            (_, Some(bytes)) => HostFile::Regular(bytes.clone()),
            (_, None) => panic!("a write without bytes"),
        };
        let backup = match (planned.plan.file_after, before.file.bytes()) {
            (HostFileAfter::Unchanged, _) | (_, None) => before.backup.clone(),
            // As the host is told: the backup from before Mimir stays, and
            // a file with Mimir's entries never becomes one (HT-M3).
            (_, Some(old)) if claude_hooks::has_entries_of_mimir(old) => before.backup.clone(),
            (_, Some(old)) => HostFile::Regular(old.to_vec()),
        };
        settings(file, backup)
    }

    fn round_trip(start: HostFile) -> (HostSettings, HostSettings) {
        let before = settings(start, HostFile::Missing);
        let set_up = plan("p", "t1", HostHooksChange::SetUp, &before, Some(&perl())).unwrap();
        assert_eq!(set_up.plan.file_after, HostFileAfter::Written);
        let middle = carried(&before, &set_up);
        let removal = plan("p", "t2", HostHooksChange::Remove, &middle, Some(&perl())).unwrap();
        (before, carried(&middle, &removal))
    }

    #[test]
    fn a_removal_gives_back_the_file_byte_for_byte_as_it_was_before_the_setup() {
        // No file: no file.
        let (before, after) = round_trip(HostFile::Missing);
        assert_eq!(after.file, before.file);
        // A file without hooks, in a form serde would not write.
        let plain = b"{\"model\":   \"opus\" ,\n\t\"zeta\": [1,2],  \"alpha\": true}\n".to_vec();
        let (before, after) = round_trip(HostFile::Regular(plain.clone()));
        assert_eq!(after.file, before.file);
        // Even without the backup: the member goes as it came.
        let before = settings(HostFile::Regular(plain.clone()), HostFile::Missing);
        let set_up = plan("p", "t", HostHooksChange::SetUp, &before, Some(&perl())).unwrap();
        let middle = settings(HostFile::Regular(set_up.after.unwrap()), HostFile::Missing);
        let removal = plan("p", "t", HostHooksChange::Remove, &middle, None).unwrap();
        assert_eq!(removal.plan.file_after, HostFileAfter::Written);
        assert_eq!(removal.after, Some(plain));
        // A file with foreign hooks, written by hand.
        let foreign =
            br#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"say"}]}]},"x":1}"#;
        let (before, after) = round_trip(HostFile::Regular(foreign.to_vec()));
        assert_eq!(after.file, before.file);
        // An empty object.
        let (before, after) = round_trip(HostFile::Regular(b"{}\n".to_vec()));
        assert_eq!(after.file, before.file);
    }

    /// Finding M10 of the council: a second setup made a backup of the file
    /// of the first, and the user's own form of the hooks was lost.
    #[test]
    fn a_removal_after_two_setups_still_gives_back_the_file_from_before_mimir() {
        let start = b"{ \"hooks\" : { \"Stop\":[ {\"hooks\":[{\"command\":\"say\",  \"type\":\"command\"}]} ] } }\n";
        let before = settings(HostFile::Regular(start.to_vec()), HostFile::Missing);
        let first = plan("p", "t", HostHooksChange::SetUp, &before, Some(&perl())).unwrap();
        let middle = carried(&before, &first);
        // The host has another sender now: the entries are written anew.
        let python = HookSender {
            kind: HookSenderKind::Python3,
            path: "/usr/bin/python3".to_owned(),
        };
        let second = plan("p", "t", HostHooksChange::SetUp, &middle, Some(&python)).unwrap();
        assert_eq!(second.plan.file_after, HostFileAfter::Written);
        let last = carried(&middle, &second);
        let removal = plan("p", "t", HostHooksChange::Remove, &last, Some(&python)).unwrap();
        assert_eq!(removal.plan.file_after, HostFileAfter::Restored);
        assert_eq!(removal.after.as_deref(), Some(&start[..]));
    }

    #[test]
    fn a_file_mimir_made_for_its_hooks_alone_goes_again() {
        let before = settings(HostFile::Missing, HostFile::Missing);
        let set_up = plan("p", "t", HostHooksChange::SetUp, &before, Some(&perl())).unwrap();
        let middle = carried(&before, &set_up);
        let removal = plan("p", "t", HostHooksChange::Remove, &middle, None).unwrap();
        assert_eq!(removal.plan.file_after, HostFileAfter::Removed);
        assert_eq!(removal.after, None);
        assert_eq!(removal.plan.hooks_after, None);
        // Something the user added meanwhile stays, and so does the file.
        let HostFile::Regular(bytes) = middle.file.clone() else {
            panic!("the setup made a file: {:?}", middle.file);
        };
        let mut object: Map<String, Value> = serde_json::from_slice(&bytes).unwrap();
        object.insert("model".to_owned(), json!("opus"));
        let changed = settings(
            HostFile::Regular(serde_json::to_vec(&object).unwrap()),
            HostFile::Missing,
        );
        let removal = plan("p", "t", HostHooksChange::Remove, &changed, None).unwrap();
        assert_eq!(removal.plan.file_after, HostFileAfter::Written);
        let left: Value = serde_json::from_slice(&removal.after.unwrap()).unwrap();
        assert_eq!(left, json!({"model": "opus"}));
    }

    #[test]
    fn a_backup_is_given_back_only_if_it_is_exactly_what_is_to_be() {
        let original = b"{ \"model\" : \"opus\" }".to_vec();
        let before = settings(HostFile::Regular(original.clone()), HostFile::Missing);
        let set_up = plan("p", "t", HostHooksChange::SetUp, &before, Some(&perl())).unwrap();
        // A backup of something else.
        let middle = settings(
            HostFile::Regular(set_up.after.clone().unwrap()),
            HostFile::Regular(b"{\"model\":\"sonnet\"}".to_vec()),
        );
        let removal = plan("p", "t", HostHooksChange::Remove, &middle, None).unwrap();
        assert_eq!(removal.plan.file_after, HostFileAfter::Written);
        let left: Value = serde_json::from_slice(&removal.after.unwrap()).unwrap();
        assert_eq!(left, json!({"model": "opus"}));
        // The backup the setup left: given back.
        let middle = settings(
            HostFile::Regular(set_up.after.unwrap()),
            HostFile::Regular(original.clone()),
        );
        let removal = plan("p", "t", HostHooksChange::Remove, &middle, None).unwrap();
        assert_eq!(removal.plan.file_after, HostFileAfter::Restored);
        assert_eq!(removal.after, Some(original));
    }

    #[test]
    fn a_link_a_foreign_an_invalid_or_a_doubled_file_is_never_planned_for() {
        let open_directory = || mimir_proto::OpenPlace {
            part: mimir_proto::OpenPart::Directory,
            why: mimir_proto::OpenWhy::Group,
        };
        let object = br#"{"a":1}"#.to_vec();
        for (file, error) in [
            (
                HostFile::Link(object.clone()),
                PlanError::ReadOnly(HostFileReadOnly::Link),
            ),
            (
                HostFile::LinkOther,
                PlanError::ReadOnly(HostFileReadOnly::Link),
            ),
            (
                HostFile::DirectoryLink,
                PlanError::ReadOnly(HostFileReadOnly::Link),
            ),
            (
                HostFile::Foreign(object.clone()),
                PlanError::ReadOnly(HostFileReadOnly::Foreign),
            ),
            (
                HostFile::Open(object.clone(), open_directory()),
                PlanError::ReadOnly(HostFileReadOnly::OpenToOthers(open_directory())),
            ),
            (
                HostFile::Regular(b"{nope".to_vec()),
                PlanError::Invalid(HostFileProblem::NotJson),
            ),
            (
                HostFile::Regular(b"[1]".to_vec()),
                PlanError::Invalid(HostFileProblem::NotObject),
            ),
            (
                HostFile::Other,
                PlanError::Invalid(HostFileProblem::NotRegularFile),
            ),
            (
                HostFile::TooLarge,
                PlanError::Invalid(HostFileProblem::TooLarge),
            ),
            (
                HostFile::Unreadable,
                PlanError::Invalid(HostFileProblem::Unreadable),
            ),
            (
                HostFile::Regular(br#"{"hooks":{},"hooks":{}}"#.to_vec()),
                PlanError::Ambiguous,
            ),
            (
                HostFile::Regular(br#"{"hooks":[]}"#.to_vec()),
                PlanError::NotEditable,
            ),
        ] {
            let at = settings(file.clone(), HostFile::Missing);
            assert_eq!(
                plan("p", "t", HostHooksChange::SetUp, &at, Some(&perl())),
                Err(error.clone()),
                "{file:?}"
            );
        }
        // Without a sender there is nothing to set up.
        let at = settings(HostFile::Missing, HostFile::Missing);
        assert_eq!(
            plan("p", "t", HostHooksChange::SetUp, &at, None),
            Err(PlanError::NoSender)
        );
    }

    #[test]
    fn the_plan_says_exactly_where_what_goes() {
        let at = settings(HostFile::Missing, HostFile::Missing);
        let planned = plan("p1", "tok", HostHooksChange::SetUp, &at, Some(&perl())).unwrap();
        assert_eq!(planned.plan.profile, "p1");
        assert_eq!(planned.plan.token, "tok");
        assert_eq!(planned.plan.path, "/home/dev/.claude/settings.json");
        assert_eq!(planned.plan.socket_directory, "/home/dev/.mimir-rs");
        assert_eq!(planned.plan.hooks_before, None);
        let after: Value =
            serde_json::from_str(planned.plan.hooks_after.as_deref().unwrap()).unwrap();
        let written: Value = serde_json::from_slice(planned.after.as_deref().unwrap()).unwrap();
        // What is shown is what is written.
        assert_eq!(written, json!({ "hooks": after }));
        assert_eq!(planned.before, Seen::missing());
        // Nothing of Mimir's to remove: nothing is written.
        let removal = plan("p1", "t", HostHooksChange::Remove, &at, None).unwrap();
        assert_eq!(removal.plan.file_after, HostFileAfter::Unchanged);
        assert_eq!(removal.after, None);
    }

    #[test]
    fn what_a_host_says_of_its_settings_is_read_whole_or_not_at_all() {
        let told = b"/home/dev\nclaude yes\nfile file 7\n{\"a\":1}backup missing 0\n";
        assert_eq!(
            parse_settings(told),
            Some(HostSettings {
                home: "/home/dev".to_owned(),
                claude_found: true,
                file: HostFile::Regular(b"{\"a\":1}".to_vec()),
                backup: HostFile::Missing,
            })
        );
        let link = b"/h\nclaude no\nfile link 2\n{}backup file 0\n";
        let read = parse_settings(link).unwrap();
        assert_eq!(read.file, HostFile::Link(b"{}".to_vec()));
        assert_eq!(read.backup, HostFile::Regular(Vec::new()));
        assert!(!read.claude_found);
        for wrong in [
            &b""[..],
            b"relative\nclaude yes\nfile missing 0\nbackup missing 0\n",
            b"/h\nclaude maybe\nfile missing 0\nbackup missing 0\n",
            b"/h\nclaude yes\nfile missing 0\n",
            b"/h\nclaude yes\nfile file 9\n{}backup missing 0\n",
            b"/h\nclaude yes\nfile file 2\n{}backup missing 0\nmore",
            b"/h\nclaude yes\nfile missing 3\nabcbackup missing 0\n",
            b"/h\nclaude yes\nfile bogus 0\nbackup missing 0\n",
            b"/h\nclaude yes\nbackup missing 0\nfile missing 0\n",
            b"/h\nclaude yes\nfile file -1\nbackup missing 0\n",
            b"/h\nclaude yes\nfile file 2 x\n{}backup missing 0\n",
        ] {
            assert_eq!(
                parse_settings(wrong),
                None,
                "{:?}",
                String::from_utf8_lossy(wrong)
            );
        }
    }

    #[test]
    fn a_socket_is_named_after_its_profile_and_the_start_of_its_device() {
        let profile = "5f0c2a9e7b3d41c8a6e2f90b1d47c3aa";
        let device = "c41d8e0f6a2b4937b5d1e8f20a6c9b34";
        assert_eq!(device_digits(device).as_deref(), Some("c41d8e0f6a2b4937"));
        let name = socket_name(profile, "c41d8e0f6a2b4937");
        // The start of the profile's id and of the device's: 64 random bits
        // each tell the profiles of one device and the devices of one user
        // apart, and the name stays short.
        assert_eq!(name, "hook-5f0c2a9e7b3d41c8-c41d8e0f6a2b4937.sock");
        // Another device, another socket; the old name is neither.
        assert_ne!(name, socket_name(profile, "0000000000000000"));
        assert_ne!(name, old_socket_name(profile));
        assert_eq!(old_socket_name(profile), format!("hook-{profile}.sock"));
        // Below a home of usual length the path has room.
        let path = join(
            &format!("/home/{}", "n".repeat(40)),
            &[&remote_directory(), &name],
        );
        assert!(path.len() <= MAX_SOCKET_PATH, "{path}");
        // Only an id of hex digits names a device.
        for wrong in [
            "",
            "c41d8e0f6a2b493",
            "C41D8E0F6A2B4937",
            "c41d8e0f6a2b493/",
            "c41d8e0f6a2b493ä",
        ] {
            assert_eq!(device_digits(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn a_path_with_a_colon_or_a_blank_cannot_be_forwarded() {
        assert!(usable_in_forward("/run/user/1000/mimir-rs/hook-a.sock"));
        for path in ["relative", "/a:b", "/a b", "/a\nb", ""] {
            assert!(!usable_in_forward(path), "{path:?}");
        }
    }

    #[test]
    fn a_second_has_room_for_fifty_lines() {
        let start = Instant::now();
        let mut rate = Rate {
            since: start,
            taken: 0,
            told: false,
        };
        for _ in 0..MAX_EVENTS_PER_SECOND {
            assert!(rate.take(start));
        }
        assert!(!rate.take(start));
        assert!(!rate.take(start + Duration::from_millis(999)));
        assert!(rate.take(start + Duration::from_secs(1)));
    }

    // The checking hook ("Hooks prüfen (PreToolUse)").

    #[test]
    fn the_checking_command_is_fixed_words_with_the_bounds_and_never_allow() {
        for (checker, run) in [(python(), " -I -c '"), (perl(), " -e '")] {
            let command = check_command(&checker, HostAgents::Personal, DIRECTORY).unwrap();
            // Behind the shell that asks, while the hooks of hosts do not
            // hold ([`HOSTS_HOLD`]; `docs/SPEC.md`, "Wer am Socket
            // antwortet"): the entry of before, word for word.
            assert_eq!(todays_check_prefix() != check_prefix(), HOSTS_HOLD);
            assert!(command.starts_with(&todays_check_prefix()), "{command}");
            assert!(
                command.starts_with(&format!(
                    "{}{}{run}",
                    todays_check_prefix(),
                    checker.path
                )),
                "{command}"
            );
            // The entry of before is still Mimir's.
            let before = command.replacen(&todays_check_prefix(), &check_prefix(), 1);
            let before = json!({"type": "command", "command": before});
            assert!(is_mimirs_check(&before));
            // Not one of the reporting entries, and the other way round.
            assert!(!command.starts_with(&command_prefix()));
            let handler = json!({"type": "command", "command": command});
            assert!(is_mimirs_check(&handler));
            assert!(!is_mimirs(&handler));
        }
        // The shell around the checker (`crate::guard::CHECK_SHELL`), and
        // the old form without it is still known as Mimir's.
        assert_eq!(
            check_prefix(),
            format!("/bin/sh -c '{}' mimir-check ", crate::guard::CHECK_SHELL)
        );
        assert_eq!(old_check_prefix(), "/bin/sh -c 'exec \"$@\"' mimir-check ");
        let old = json!({"type": "command", "command": format!("{}/usr/bin/perl -e x", old_check_prefix())});
        assert!(is_mimirs_check(&old));
        // So is the form behind the shell without its deadline.
        assert_eq!(
            previous_check_prefix(),
            format!(
                "/bin/sh -c '{}' mimir-check ",
                crate::guard::PREVIOUS_CHECK_SHELL
            )
        );
        assert_ne!(previous_check_prefix(), check_prefix());
        let previous = json!({"type": "command", "command": format!("{}/usr/bin/perl -e x", previous_check_prefix())});
        assert!(is_mimirs_check(&previous));
        for shell in [
            crate::guard::CHECK_SHELL,
            crate::guard::BRACKET_CHECK_SHELL,
            crate::guard::TRUSTING_CHECK_SHELL,
            crate::guard::INHERITING_CHECK_SHELL,
            crate::guard::PREVIOUS_CHECK_SHELL,
        ] {
            assert!(!shell.contains('\''));
            assert!(!shell.contains('!'));
        }
        // The deadline of the shell (`timeout` at a fixed place, never from
        // `PATH`) ends the checker, `KILL` included, before Claude Code's
        // timeout.
        let shell = crate::guard::CHECK_SHELL;
        // No `[` any more: a function of that name could answer for it
        // (finding R19 of the seventh review).
        assert!(shell.starts_with(
            "set +efu; unset -f printf; T=/usr/bin/timeout; if { :; } 2>/dev/null <\"$T\"; then :; else T=/bin/timeout; fi; if { :; } 2>/dev/null <\"$T\"; then "
        ));
        assert!(shell.contains(&format!(
            "if {{ :; }} 2>/dev/null <\"$T\"; then set -- \"$T\" -k {} {} \"$@\"; fi; ",
            crate::guard::CHECK_KILL_AFTER_SECONDS,
            crate::guard::CHECK_DEADLINE_SECONDS
        )));
        // The checker starts with nothing of the agent's environment but
        // Mimir's two variables (finding P7 of the fifth review), by an
        // `env` that is not looked up either.
        assert!(shell.contains(
            "E=/usr/bin/env; if { :; } 2>/dev/null <\"$E\"; then :; else E=/bin/env; fi; "
        ));
        assert!(shell.contains("unset LD_PRELOAD LD_LIBRARY_PATH LD_AUDIT; "));
        assert!(shell.contains("o=$(\"$E\" -i PATH=/usr/bin:/bin "));
        assert!(shell.contains(" \"$@\" 2>/dev/null); c=$?; "));
        assert_eq!(crate::guard::CHECK_DEADLINE_SECONDS, 5);
        assert_eq!(crate::guard::CHECK_KILL_AFTER_SECONDS, 2);
        assert_eq!(crate::guard::HOOK_TIMEOUT, 15);
        // Nothing in the background, nothing waited for but the checker:
        // no process of the shell can outlive the hook (the watcher of the
        // first draft could, `docs/BLOCKED.md`).
        for word in ["&", "wait", "trap", "sleep", "kill", "eval"] {
            assert!(!shell.split([' ', ';']).any(|part| part == word), "{word}");
        }
        assert!(!shell.contains(" & "));
        for script in [CHECK_PYTHON, CHECK_PERL] {
            // One word in single quotes for any shell.
            assert!(!script.contains('\''));
            assert!(!script.contains('!'));
            // It never says allow; it asks when it cannot tell.
            assert!(!script.contains("allow\""));
            assert!(!script.contains("allow}"));
            // The bar list of a host, and the reasons for its denials.
            // The production change this fails for: a reason of the judge
            // for a denial that a script words another way, or the two new
            // denials of a host that decides only its bar list
            // (`program_unreadable`, `too_long`) missing in one of them.
            for verdict in [
                crate::guard::Verdict::deny("bar"),
                crate::guard::Verdict::deny("hidden_glob"),
                crate::guard::Verdict::deny("program_unreadable"),
                crate::guard::Verdict::deny("too_long"),
            ] {
                let reason = crate::guard::reason(&verdict)
                    .replace("(rule bar)", "(rule %s)")
                    .replace("(rule hidden_glob)", "(rule %s)")
                    .replace("(rule program_unreadable)", "(rule %s)")
                    .replace("(rule too_long)", "(rule %s)");
                assert!(script.contains(&reason), "{reason}");
                assert!(script.contains(verdict.rule), "{}", verdict.rule);
            }
            assert!(script.contains(mimir_judge::bar::PIPE.trim_start_matches('@')));
            for rule in [
                "mimir_unreachable",
                "mimir_late",
                "mimir_unreadable",
                "too_long",
                "check_failed",
            ] {
                assert!(script.contains(rule), "{rule}");
                assert!(crate::guard::RULES.contains(&rule));
            }
            // The tools and their judged fields, as the core reads them.
            for tool in crate::guard::TOOLS {
                assert!(script.contains(tool), "{tool}");
                for field in crate::guard::judged_fields(tool).unwrap() {
                    assert!(script.contains(field), "{tool} {field}");
                }
            }
            // The bounds of the guard.
            assert!(script.contains(&crate::guard::MAX_INPUT.to_string()));
            assert!(script.contains(&(crate::guard::MAX_CHECK_LINE + 1).to_string()));
            // One bound for a judged field, in the judge and in both
            // scripts (finding L2 of the third review of the judge).
            assert!(script.contains(&format!("> {}", crate::guard::MAX_FIELD)));
            // The reasons Claude is given are the guard's.
            // A rule the guard knows: an unknown word would be read as
            // "unreadable" and stand in the reason in its place.
            for verdict in [
                crate::guard::Verdict::deny("ssh_files"),
                crate::guard::Verdict::ask("rm"),
            ] {
                let reason = crate::guard::reason(&verdict)
                    .replace("(rule ssh_files)", "(rule %s)")
                    .replace("(rule rm)", "(rule %s)");
                assert!(script.contains(&reason), "{reason}");
            }
        }
        assert!(CHECK_PYTHON.contains("signal.alarm(3)"));
        assert!(CHECK_PYTHON.contains("settimeout(2.5)"));
        assert!(CHECK_PERL.contains("alarm 3"));
        // The alarm is armed first, before any module is loaded (`_signal`
        // is built into the interpreter; `signal` would load `enum`; perl
        // loads its `use` while compiling, so the alarm is in `BEGIN`).
        // Until the handler is installed, the alarm ends the checker
        // without output, which the shell turns into "ask". Once armed it
        // is not armed again: the bound counts from the start.
        assert!(CHECK_PYTHON.starts_with("import _signal; _signal.alarm(3); import "));
        // It is only switched off, as the first thing an answer does:
        // going off between the answer and the end it would print a second
        // one, and two lines are no decision (finding Q11 of the sixth
        // review).
        // Since finding R36 of the seventh review one function writes,
        // once, in one call to the system; it switches the alarm off
        // before it does (`tests/guard_scripts.rs` holds its form).
        assert_eq!(CHECK_PYTHON.matches("alarm(").count(), 2);
        let out = CHECK_PYTHON
            .split_once("def out(x):\n")
            .and_then(|(_, rest)| rest.split_once("\ndef "))
            .map(|(body, _)| body)
            .expect("the function that writes");
        assert!(
            out.find("signal.alarm(0)").expect("the alarm goes off")
                < out.find("os.write(1,").expect("the write")
        );
        assert!(!CHECK_PYTHON.contains("sys.stdout"));
        assert!(
            CHECK_PYTHON.find("_signal.alarm(3)").unwrap()
                < CHECK_PYTHON.find("signal.signal(signal.SIGALRM").unwrap()
        );
        assert!(CHECK_PERL.starts_with("BEGIN { alarm 3 } use "));
        assert_eq!(CHECK_PERL.matches("alarm ").count(), 1);
        assert_eq!(CHECK_PERL.matches("alarm(").count(), 1);
        assert!(CHECK_PERL.contains("sub out_ { return if $Z++; alarm(0); syswrite(STDOUT, "));
        assert_eq!(CHECK_PERL.matches("STDOUT").count(), 1);
        assert!(CHECK_PERL.find("alarm 3").unwrap() < CHECK_PERL.find("$SIG{ALRM}").unwrap());
        assert_eq!(crate::guard::HOOK_PATIENCE_SECONDS, 3);
        assert_eq!(crate::guard::ANSWER_PATIENCE_MS, 2500);
        // A checker of a path that is not plain gets no command.
        let odd = HookSender {
            kind: HookSenderKind::Python3,
            path: "/usr/bin/python3; rm -rf ~".to_owned(),
        };
        assert_eq!(check_command(&odd, HostAgents::Personal, DIRECTORY), None);
    }

    // Finding N3 of the fourth review: the directory of the sockets stands
    // in the entry, where the environment cannot take it away.

    #[test]
    fn the_checking_command_names_the_directory_of_the_sockets_as_its_last_word() {
        for agents in HostAgents::ALL {
            let command = check_command(&python(), agents, DIRECTORY).unwrap();
            assert!(
                command.ends_with(&format!(" {} {DIRECTORY}", agents.word())),
                "{command}"
            );
        }
        // A directory the shell would read otherwise gets no command.
        for odd in [
            "",
            "relative/.mimir-rs",
            "/home/a b/.mimir-rs",
            "/home/a'b/.mimir-rs",
            "/home/a\"b/.mimir-rs",
            "/home/a!b/.mimir-rs",
            "/home/a\\b/.mimir-rs",
            "/home/a:b/.mimir-rs",
            "/home/a\nb/.mimir-rs",
        ] {
            assert_eq!(
                check_command(&python(), HostAgents::Personal, odd),
                None,
                "{odd:?}"
            );
        }
        // A setup writes it from the home the host told.
        let at = settings(HostFile::Missing, HostFile::Missing);
        let set_up = checked_plan(HostHooksChange::SetUp, &at);
        let written: Value = serde_json::from_slice(set_up.after.as_deref().unwrap()).unwrap();
        assert!(is_checking_on(
            &written["hooks"],
            Some((&python(), HostAgents::Personal, DIRECTORY))
        ));
        assert!(!is_checking_on(
            &written["hooks"],
            Some((&python(), HostAgents::Personal, "/home/other/.mimir-rs"))
        ));
        // A home the entry cannot name: no plan that checks, and it says
        // why.
        let mut odd_home = settings(HostFile::Missing, HostFile::Missing);
        odd_home.home = "/home/a b".to_owned();
        assert_eq!(
            plan_checked(
                "p",
                "t",
                HostHooksChange::SetUp,
                &odd_home,
                Some(&perl()),
                Checking::With(&python(), HostAgents::Personal)
            ),
            Err(PlanError::HomeUnusable)
        );
    }

    #[test]
    fn the_bar_list_of_a_host_is_the_last_word_and_the_entry_without_one_is_as_before() {
        let bar = mimir_judge::bar::destructive();
        for checker in [python(), perl()] {
            for agents in HostAgents::ALL {
                let plain = check_command(&checker, agents, DIRECTORY).unwrap();
                assert_eq!(
                    check_command_with(&checker, agents, DIRECTORY, None),
                    Some(plain.clone())
                );
                let with = check_command_with(&checker, agents, DIRECTORY, Some(&bar)).unwrap();
                let word = with.strip_prefix(&format!("{plain} ")).unwrap();
                assert!(word.starts_with("'bar=rm,rmdir,"), "{word}");
                assert!(!word.contains([' ', '!', '"', '$', '`', '\\']), "{word}");
                assert!(is_whole_check(&with));
                // A list that is none of Mimir's is no entry of Mimir's.
                for odd in [
                    format!("{plain} 'bar='"),
                    format!("{plain} 'bar=rm;x'"),
                    format!("{plain} bar=rm bar=rm"),
                ] {
                    assert!(!is_whole_check(&odd), "{}", &odd[plain.len()..]);
                }
            }
        }
        let hooks = add_checking_with(
            &Value::Null,
            &python(),
            HostAgents::Autonomous,
            DIRECTORY,
            Some(&bar),
        )
        .unwrap();
        assert!(is_checking_on(&hooks, None));
        assert!(
            remove_checking(&hooks).is_null() || claude_hooks::is_empty(&remove_checking(&hooks))
        );
    }

    #[test]
    fn an_entry_of_the_script_before_the_directory_is_mimirs_but_not_checking_and_a_setup_replaces_it(
    ) {
        let today = check_command(&python(), HostAgents::Personal, DIRECTORY).unwrap();
        let before = today
            .strip_suffix(&format!(" {DIRECTORY}"))
            .unwrap()
            .to_owned();
        let handler = json!({"type": "command", "command": before, "timeout": 15});
        assert!(is_mimirs_check(&handler));
        let hooks = json!({"PreToolUse": [{
            "matcher": crate::guard::MATCHER,
            "hooks": [handler],
        }]});
        assert!(!is_checking_on(
            &hooks,
            Some((&python(), HostAgents::Personal, DIRECTORY))
        ));
        let text = serde_json::to_vec(&json!({ "hooks": hooks })).unwrap();
        let at = settings(HostFile::Regular(text), HostFile::Missing);
        let set_up = checked_plan(HostHooksChange::SetUp, &at);
        let written: Value = serde_json::from_slice(set_up.after.as_deref().unwrap()).unwrap();
        let checking: Vec<&Value> = written["hooks"]["PreToolUse"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|group| group["hooks"].as_array().unwrap())
            .filter(|handler| is_mimirs_check(handler))
            .collect();
        assert_eq!(checking.len(), 1, "{written}");
        assert_eq!(checking[0]["command"], today.as_str());
    }

    #[test]
    fn an_entry_without_the_deadline_or_with_a_short_timeout_is_mimirs_but_not_checking_and_a_setup_replaces_it(
    ) {
        let today = check_command(&python(), HostAgents::Personal, DIRECTORY).unwrap();
        let rest = today.strip_prefix(&todays_check_prefix()).unwrap();
        let previous = format!("{}{rest}", previous_check_prefix());
        // Written behind the shell that asks, until 1 January 2027, with the
        // timeout of then.
        let asking = format!("{}{rest}", check_prefix());
        // Written before the environment of the checker was cleaned
        // (finding P7 of the fifth review), with today's timeout.
        let [_, trusting, inheriting, _] = crate::guard::former_check_prefixes(&check_name());
        assert_ne!(inheriting, check_prefix());
        let inheriting = format!("{inheriting}{rest}");
        // And before the shell took functions away (finding Q3 of the
        // sixth review).
        assert_ne!(trusting, check_prefix());
        let trusting = format!("{trusting}{rest}");
        let mut rows = vec![
            (trusting, json!(15)),
            (inheriting, json!(15)),
            // Written before the deadline came, with the timeout of then.
            (previous.clone(), json!(10)),
            (previous, json!(15)),
            // Today's command with a timeout Claude Code would kill the
            // shell at before the checker's deadline has ended it.
            (today.clone(), json!(10)),
            (today.clone(), json!(5)),
            (today.clone(), json!("15")),
        ];
        if HOSTS_HOLD {
            // Then the entry that asks is one of before, and the timeout of
            // one is too short for an entry that holds.
            rows.push((asking.clone(), json!(15)));
            rows.push((asking, json!(600)));
            rows.push((today.clone(), json!(15)));
            rows.push((today.clone(), json!(crate::guard::HOLD_HOOK_TIMEOUT - 1)));
        } else {
            assert_eq!(asking, today);
        }
        for (command, timeout) in rows {
            let handler = json!({"type": "command", "command": command, "timeout": timeout});
            assert!(is_mimirs_check(&handler));
            let hooks = json!({"PreToolUse": [{
                "matcher": crate::guard::MATCHER,
                "hooks": [handler],
            }]});
            assert!(!is_checking_on(&hooks, None), "{timeout}");
            assert!(!is_checking_on(
                &hooks,
                Some((&python(), HostAgents::Personal, DIRECTORY))
            ));
            let text = serde_json::to_vec(&json!({ "hooks": hooks })).unwrap();
            let at = settings(HostFile::Regular(text), HostFile::Missing);
            let set_up = checked_plan(HostHooksChange::SetUp, &at);
            let written: Value = serde_json::from_slice(set_up.after.as_deref().unwrap()).unwrap();
            assert!(is_checking_on(
                &written["hooks"],
                Some((&python(), HostAgents::Personal, DIRECTORY))
            ));
            // Exactly one checking entry: today's, with the long timeout.
            let checking: Vec<&Value> = written["hooks"]["PreToolUse"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|group| group["hooks"].as_array().unwrap())
                .filter(|handler| is_mimirs_check(handler))
                .collect();
            assert_eq!(checking.len(), 1, "{written}");
            assert_eq!(checking[0]["command"], today.as_str());
            assert_eq!(
                checking[0]["timeout"],
                claude_hooks::checker_timeout(&today)
            );
            assert_eq!(
                claude_hooks::checker_timeout(&today) == crate::guard::HOOK_TIMEOUT,
                !HOSTS_HOLD
            );
        }
        // No timeout is Claude Code's default of 600 seconds.
        let hooks = json!({"PreToolUse": [{
            "matcher": crate::guard::MATCHER,
            "hooks": [{"type": "command", "command": today}],
        }]});
        assert!(is_checking_on(&hooks, None));
    }

    /// Finding P14 of the fifth review: without a checker to compare with,
    /// any entry that began like today's counted as checking.
    #[test]
    fn an_entry_that_only_begins_like_the_checking_one_is_mimirs_but_never_checking() {
        let hooks = |handler: Value| {
            json!({"PreToolUse": [{
                "matcher": crate::guard::MATCHER,
                "hooks": [handler],
            }]})
        };
        for checker in [python(), perl()] {
            for agents in HostAgents::ALL {
                // The last directory needs quotes in a shell.
                for directory in [DIRECTORY, "/home/other/.mimir-rs-dev", "/home/a(b)/.x"] {
                    let command = check_command(&checker, agents, directory).unwrap();
                    let whole = hooks(claude_hooks::checking_handler(&command));
                    assert!(is_checking_on(&whole, None), "{directory}");
                    assert!(is_checking_on(&whole, Some((&checker, agents, directory))));
                }
            }
        }
        let today = check_command(&python(), HostAgents::Personal, DIRECTORY).unwrap();
        let prefix = todays_check_prefix();
        for command in [
            // Another program behind the shell, or none.
            format!("{prefix}/bin/echo none"),
            prefix.clone(),
            format!("{prefix}/usr/local/bin/python3 -I -c 'print(1)' personal {DIRECTORY}"),
            // Today's with something more, or with less.
            format!("{today} x"),
            format!("{today}; true"),
            format!("{today} "),
            today.replace(" -I -c ", " -c "),
            today.replace("personal", "whatever"),
            today.strip_suffix(DIRECTORY).unwrap().to_owned(),
            // A script that is not today's.
            today.replacen("undecided", "none", 1),
        ] {
            let handler = claude_hooks::checking_handler(&command);
            assert!(is_mimirs_check(&handler), "{command}");
            assert!(!is_checking_on(&hooks(handler), None), "{command}");
        }
        // Whole, but with a member that takes its word away.
        let mut background = claude_hooks::checking_handler(&today);
        background["async"] = json!(true);
        assert!(is_mimirs_check(&background));
        let background = hooks(background);
        assert!(!is_checking_on(&background, None));
        assert!(!is_checking_on(
            &background,
            Some((&python(), HostAgents::Personal, DIRECTORY))
        ));
    }

    fn checked_plan(change: HostHooksChange, at: &HostSettings) -> Planned {
        plan_checked(
            "p",
            "t",
            change,
            at,
            Some(&perl()),
            Checking::With(&python(), HostAgents::Personal),
        )
        .unwrap()
    }

    #[test]
    fn a_setup_that_checks_writes_the_hook_and_the_rules_and_a_removal_gives_the_file_back() {
        let starts = [
            HostFile::Missing,
            HostFile::Regular(b"{\"model\":   \"opus\" ,\n\t\"zeta\": [1,2]}\n".to_vec()),
            HostFile::Regular(
                b"{\"permissions\": {\"allow\": [\"Bash(ls)\"], \"deny\": [\"Read(./.env)\"]}}"
                    .to_vec(),
            ),
        ];
        for start in starts {
            let before = settings(start.clone(), HostFile::Missing);
            let set_up = checked_plan(HostHooksChange::SetUp, &before);
            assert!(set_up.plan.checking);
            let hooks: Value =
                serde_json::from_str(set_up.plan.hooks_after.as_deref().unwrap()).unwrap();
            assert!(is_checking_on(
                &hooks,
                Some((&python(), HostAgents::Personal, DIRECTORY))
            ));
            assert!(!is_checking_on(
                &hooks,
                Some((&perl(), HostAgents::Personal, DIRECTORY))
            ));
            assert!(is_checking_on(&hooks, None));
            let permissions: Value =
                serde_json::from_str(set_up.plan.permissions_after.as_deref().unwrap()).unwrap();
            assert!(crate::guard::has_deny_rules(&permissions));
            // What is shown is what is written.
            let written: Value = serde_json::from_slice(set_up.after.as_deref().unwrap()).unwrap();
            assert_eq!(written["hooks"], hooks);
            assert_eq!(written["permissions"], permissions);
            let middle = carried(&before, &set_up);
            // Removed: byte for byte, also without a checker at hand.
            let removal = plan("p", "t2", HostHooksChange::Remove, &middle, None).unwrap();
            assert!(!removal.plan.checking);
            assert_eq!(carried(&middle, &removal).file, before.file, "{start:?}");
        }
    }

    #[test]
    fn rules_the_user_wrote_stay_unless_mimirs_checking_hook_goes_with_them() {
        let own = br#"{"permissions":{"deny":["Read(~/.ssh/**)"]}}"#.to_vec();
        let at = settings(HostFile::Regular(own.clone()), HostFile::Missing);
        // A setup that does not check leaves them.
        let set_up = plan("p", "t", HostHooksChange::SetUp, &at, Some(&perl())).unwrap();
        let written: Value = serde_json::from_slice(set_up.after.as_deref().unwrap()).unwrap();
        assert_eq!(written["permissions"], json!({"deny": ["Read(~/.ssh/**)"]}));
        assert_eq!(
            set_up.plan.permissions_after,
            set_up.plan.permissions_before
        );
        // A removal of reporting alone leaves them.
        let middle = carried(&at, &set_up);
        let removal = plan("p", "t", HostHooksChange::Remove, &middle, None).unwrap();
        assert_eq!(carried(&middle, &removal).file, at.file);
        // A setup that stops checking takes the checking hook and Mimir's
        // rules out, keeps reporting, and leaves the rule the user had
        // before Mimir: the backup beside the file, as the host keeps it,
        // says which that is.
        //
        // Changed on 25 December 2026 (finding M1 of the audit of the hooks
        // on hosts): this test built a host without the backup and held
        // that `permissions` is gone afterwards, the user's own rule with
        // it. With `rules_out.permissions` replaced by
        // `guard::remove_deny_rules(&before_permissions)` in
        // `plan_recorded` it fails again.
        let checking = checked_plan(HostHooksChange::SetUp, &at);
        let checked = carried(&at, &checking);
        assert_eq!(checked.backup, at.file);
        let off = plan("p", "t", HostHooksChange::SetUp, &checked, Some(&perl())).unwrap();
        let written: Value = serde_json::from_slice(off.after.as_deref().unwrap()).unwrap();
        assert!(!is_checking_on(&written["hooks"], None));
        assert!(entries(&written["hooks"], Some(&perl()))
            .iter()
            .all(|entry| entry.on));
        assert_eq!(
            written["permissions"],
            json!({"deny": ["Read(~/.ssh/**)"]}),
            "{written}"
        );
        assert_eq!(
            off.plan.kept_rules,
            Some(mimir_proto::KeptRules {
                rules: vec!["Read(~/.ssh/**)".to_owned()],
                why: mimir_proto::KeptRulesWhy::YoursBefore,
            })
        );
        // A removal gives the file back byte for byte, the user's rule in
        // it: Mimir was the only writer since.
        let removal = plan("p", "t", HostHooksChange::Remove, &checked, None).unwrap();
        assert_eq!(removal.plan.file_after, HostFileAfter::Restored);
        assert_eq!(carried(&checked, &removal).file, at.file);
        // Without the file from before Mimir nobody can say whose the rules
        // are: none is taken, and the plan says so.
        let unknown = settings(checked.file.clone(), HostFile::Missing);
        let removal = plan("p", "t", HostHooksChange::Remove, &unknown, None).unwrap();
        let written: Value = serde_json::from_slice(removal.after.as_deref().unwrap()).unwrap();
        assert!(written.get("hooks").is_none(), "{written}");
        assert!(crate::guard::has_deny_rules(&written["permissions"]));
        let kept = removal.plan.kept_rules.expect("the rules that stay");
        assert_eq!(kept.rules.len(), crate::guard::DENY_RULES.len());
        assert_eq!(kept.why, mimir_proto::KeptRulesWhy::NotKnown);
        // A setup that checks takes no rule out and names none.
        assert_eq!(checking.plan.kept_rules, None);
        // Checking without a checker: no plan.
        assert_eq!(
            plan_checked(
                "p",
                "t",
                HostHooksChange::SetUp,
                &at,
                Some(&perl()),
                Checking::NoChecker
            ),
            Err(PlanError::NoChecker)
        );
    }
}
