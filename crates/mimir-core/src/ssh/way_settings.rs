//! What `ssh` makes of a way, as one digest, for the word "as last time" in
//! the question about it (`docs/SPEC.md`, "Die Frage nach dem Weg"; finding
//! R31 of the seventh review).
//!
//! The user, host and port of a profile do not say where a login goes: the
//! user's own SSH settings may give the host another name (`HostName`) or
//! send the connection through a program (`ProxyCommand`), and the profile
//! has a way to log in beside its name. `ssh -G` says what comes of all of
//! it. It reads the settings and connects to nothing; a `Match exec` of
//! the user's settings runs, as it does for every `ssh`.
//!
//! Only a closed list of what it prints counts ([`COUNTS`]): where the
//! connection goes and through what, whose key counts as the host's, what
//! the login offers, what the host gets of this machine, what runs here.
//! The lists of algorithms and what only looks different are left out: they
//! change with every version of `ssh`, and a question that says "differs"
//! after each update of the system would teach the user to say yes to it.

use sha2::{Digest, Sha256};

use super::chain::HopLogin;
use super::{dump_by, SshHost, NO_CONNECTION};
use mimir_proto::ssh::SshProfile;

/// The names of `ssh -G` that count, sorted.
const COUNTS: [&str; 53] = [
    "addkeystoagent",
    "addressfamily",
    "bindaddress",
    "bindinterface",
    "canonicaldomains",
    "canonicalizehostname",
    "certificatefile",
    "checkhostip",
    "dynamicforward",
    "enablesshkeysign",
    "forwardagent",
    "forwardx11",
    "forwardx11trusted",
    "gatewayports",
    "globalknownhostsfile",
    "gssapiauthentication",
    "gssapidelegatecredentials",
    "gssapikeyexchange",
    "hostbasedauthentication",
    "hostkeyalias",
    "hostname",
    "identitiesonly",
    "identityagent",
    "identityfile",
    "kbdinteractiveauthentication",
    "knownhostscommand",
    "localcommand",
    "localforward",
    "nohostauthenticationforlocalhost",
    "passwordauthentication",
    "permitlocalcommand",
    "permitremoteopen",
    "pkcs11provider",
    "port",
    "preferredauthentications",
    "proxycommand",
    "proxyjump",
    "proxyusefdpass",
    "pubkeyauthentication",
    "remotecommand",
    "remoteforward",
    "requiredrsasize",
    "revokedhostkeys",
    "securitykeyprovider",
    "sendenv",
    "setenv",
    "stricthostkeychecking",
    "tunnel",
    "tunneldevice",
    "updatehostkeys",
    "user",
    "userknownhostsfile",
    "verifyhostkeydns",
];

/// The lines of a dump that count, in the order `ssh` printed them (it is
/// the order in which it offers keys), with the two ways it writes yes and
/// no as one.
fn counted<'a>(dump: &'a str, left_out: &'a [&str]) -> impl Iterator<Item = String> + 'a {
    dump.lines().filter_map(move |line| {
        let (name, value) = line.split_once(' ')?;
        let name = name.to_ascii_lowercase();
        if COUNTS.binary_search(&name.as_str()).is_err() || left_out.contains(&name.as_str()) {
            return None;
        }
        let value = match value.trim() {
            "true" => "yes",
            "false" => "no",
            other => other,
        };
        Some(format!("{name} {value}"))
    })
}

/// The digest of the login as the profile names it and of what `ssh` makes
/// of its hosts. Every part is written with its length, so that no two sets
/// of parts read alike.
fn digest(profile: &SshProfile, dumps: &[Vec<String>]) -> Option<String> {
    let login = serde_json::to_string(&(
        &profile.auth,
        &profile.key_path,
        &profile.login,
        &profile.other_keys,
        // The whole way: every jump host with the place of its secret.
        &profile.jumps,
    ))
    .ok()?;
    let mut hash = Sha256::new();
    let mut part = |text: &str| {
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
    };
    part(&login);
    for dump in dumps {
        part(&dump.len().to_string());
        for line in dump {
            part(line);
        }
    }
    Some(
        hash.finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    )
}

/// What Mimir sets itself for the `ssh` to a host on the way and so does not
/// count there. `through_mimir`: Mimir names the program that leads to this
/// host (the target of a profile with jump hosts, and every jump host but
/// the first). The first jump host is reached as the user's own settings
/// say: there `ProxyCommand` and `ProxyJump` decide where the whole way
/// starts, and they count.
fn left_out(hop: bool, through_mimir: bool) -> Vec<&'static str> {
    let mut names = Vec::new();
    if hop {
        // The agent of the session has another path after each login to
        // the desktop, and Mimir names it itself (`chain::jump_agent`).
        names.push("identityagent");
    }
    if through_mimir {
        names.extend(["proxycommand", "proxyjump"]);
    }
    names
}

impl SshHost {
    /// The digest of what `ssh` makes of the way of this host and of every
    /// one of its jump hosts. `None` where `ssh -G` could not be asked for
    /// each of them: then it is not known whether anything is as it was.
    pub(crate) async fn way_settings(&self) -> Option<String> {
        let own = dump_by(
            self.client.process(),
            self.options_on(NO_CONNECTION),
            &self.profile.host,
        )
        .await?;
        let hops = self.profile.jumps.len();
        let mut dumps = vec![counted(&own, &left_out(false, hops > 0)).collect()];
        // One dump per jump host, in the order of the way: a change of what
        // the settings make of the fifth counts as one of the first does.
        for index in 0..hops {
            let words = self.hop_words(index, &HopLogin::default(), true);
            let dump = self.hop_dump(index, words).await?;
            dumps.push(counted(&dump, &left_out(true, index > 0)).collect());
        }
        digest(&self.profile, &dumps)
    }
}

#[cfg(test)]
#[path = "way_settings_tests.rs"]
mod tests;
