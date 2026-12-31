//! What `ssh` and its kin run on this machine, and what they write here: the
//! options that name a program (`-o ProxyCommand=…`, `scp -S`), a file of
//! options (`-F`), a log (`-E`). Findings M1 and M3 of the review of
//! `cee393bc`.

use super::super::segment::{ssh_options, SCP_VALUE_OPTIONS, SSH_VALUE_OPTIONS};
use super::super::Found;
use super::carriers::{option_values, Carried, Words};

/// Options of `ssh -o` whose value is a command line for this machine.
const RUN_HERE: [&str; 3] = ["proxycommand", "localcommand", "knownhostscommand"];

/// Options of `ssh -o` that run nothing here and read no file that could
/// say what runs. One that is not among them is asked about.
const HARMLESS: [&str; 71] = [
    "addkeystoagent",
    "addressfamily",
    "batchmode",
    "bindaddress",
    "bindinterface",
    "canonicaldomains",
    "canonicalizefallbacklocal",
    "canonicalizehostname",
    "canonicalizemaxdots",
    "casignaturealgorithms",
    "channeltimeout",
    "checkhostip",
    "ciphers",
    "clearallforwardings",
    "compression",
    "connectionattempts",
    "connecttimeout",
    "controlmaster",
    "controlpath",
    "controlpersist",
    "dynamicforward",
    "enableescapecommandline",
    "escapechar",
    "exitonforwardfailure",
    "fingerprinthash",
    "forkafterauthentication",
    "forwardagent",
    "forwardx11",
    "forwardx11timeout",
    "forwardx11trusted",
    "gatewayports",
    "globalknownhostsfile",
    "gssapiauthentication",
    "gssapidelegatecredentials",
    "hashknownhosts",
    "hostbasedauthentication",
    "hostkeyalgorithms",
    "hostkeyalias",
    "hostname",
    "identitiesonly",
    "ipqos",
    "kbdinteractiveauthentication",
    "kexalgorithms",
    "localforward",
    "loglevel",
    "logverbose",
    "macs",
    "nohostauthenticationforlocalhost",
    "numberofpasswordprompts",
    "obscurekeystroketiming",
    "passwordauthentication",
    "permitremoteopen",
    "port",
    "preferredauthentications",
    "proxyjump",
    "pubkeyacceptedalgorithms",
    "pubkeyauthentication",
    "rekeylimit",
    "remoteforward",
    "requesttty",
    "sendenv",
    "serveralivecountmax",
    "serveraliveinterval",
    "sessiontype",
    "setenv",
    "stricthostkeychecking",
    "tcpkeepalive",
    "updatehostkeys",
    "user",
    "userknownhostsfile",
    "verifyhostkeydns",
];

/// Whether a program hands a command to another machine.
pub(super) fn is_ssh(program: &str) -> bool {
    matches!(program, "ssh" | "slogin" | "autossh")
}

/// How many of these words are for `ssh` itself: its options and the host.
/// Behind them stands the command for the host.
fn own_words(arguments: &[&str]) -> usize {
    let arguments: Vec<String> = arguments.iter().map(|word| (*word).to_owned()).collect();
    // What the options name was judged already; here they are only skipped.
    let mut skipped = Found::default();
    let Some((_, after)) =
        ssh_options(&arguments, SSH_VALUE_OPTIONS, &mut skipped).split_first()
    else {
        return arguments.len();
    };
    arguments.len() - ssh_options(after, SSH_VALUE_OPTIONS, &mut skipped).len()
}

/// The command `ssh` hands to the host, as one line; `None` where there is
/// none.
pub(super) fn remote_line(arguments: &[&str]) -> Option<String> {
    let remote = &arguments[own_words(arguments)..];
    (!remote.is_empty()).then(|| remote.join(" "))
}

/// The words that are for `ssh` itself. `autossh` takes options of its own
/// that `ssh` does not know: all of its words count.
fn for_itself<'a>(program: &str, words: Words<'a>) -> Words<'a> {
    if program == "ssh" || program == "slogin" {
        words.to(own_words(words.texts))
    } else {
        words
    }
}

/// An option of `ssh -o`, taken apart: its name in small letters, and what
/// it is set to.
fn named_option(value: &str) -> (String, &str) {
    let value = value.trim_start();
    let end = value
        .find(|one: char| !one.is_ascii_alphanumeric())
        .unwrap_or(value.len());
    let set_to = value[end..].trim_start_matches([' ', '\t', '=']);
    (value[..end].to_ascii_lowercase(), set_to)
}

/// What `ssh`, `scp` and `sftp` run on this machine.
pub(super) fn carried(program: &str, words: Words<'_>, found: &mut Carried) {
    let words = for_itself(program, words);
    let letters = if is_ssh(program) {
        SSH_VALUE_OPTIONS
    } else {
        SCP_VALUE_OPTIONS
    };
    for (at, value) in option_values(words.texts, "o", letters, &[]) {
        by_name(value, words.raws[at], found);
    }
    // A file of options, and a library that is loaded.
    let unread = if is_ssh(program) { "FI" } else { "F" };
    found.unread |= !option_values(words.texts, unread, letters, &[]).is_empty();
    if !is_ssh(program) {
        // The program in place of `ssh`, and a server started here.
        for (at, value) in option_values(words.texts, "SD", letters, &[]) {
            found.line(value, words.raws[at]);
        }
    }
}

/// One option of `-o`.
pub(super) fn by_name(value: &str, raw: &str, found: &mut Carried) {
    let (name, set_to) = named_option(value);
    if RUN_HERE.contains(&name.as_str()) || name == "remotecommand" {
        found.line(set_to, raw);
    } else if !HARMLESS.contains(&name.as_str()) {
        found.unread = true;
    }
}

/// `sshfs`: options of its own and those of `ssh`, with commas between.
pub(super) fn mounting(words: Words<'_>, found: &mut Carried) {
    found.unread |= !option_values(words.texts, "F", "opF", &[]).is_empty();
    for (at, value) in option_values(words.texts, "o", "opF", &[]) {
        for one in value.split(',') {
            let (name, _) = named_option(one);
            if let Some(command) = one.strip_prefix("ssh_command=") {
                found.line(command, words.raws[at]);
            } else if RUN_HERE.contains(&name.as_str()) {
                by_name(one, words.raws[at], found);
            }
        }
    }
}

/// The files `ssh` writes on this machine: its log, and the hosts it
/// learned.
pub(super) fn writes<'a>(program: &str, arguments: &[&'a str]) -> Vec<&'a str> {
    let own = if program == "autossh" {
        arguments.len()
    } else {
        own_words(arguments)
    };
    let words = &arguments[..own];
    let mut files: Vec<&str> = option_values(words, "E", SSH_VALUE_OPTIONS, &[])
        .into_iter()
        .map(|(_, value)| value)
        .collect();
    for (_, value) in option_values(words, "o", SSH_VALUE_OPTIONS, &[]) {
        let (name, set_to) = named_option(value);
        if name == "userknownhostsfile" {
            files.extend(set_to.split_whitespace().filter(|file| *file != "none"));
        }
    }
    files
}
