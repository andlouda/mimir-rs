//! The tools that open an address in the user's browser (`open_reference`,
//! `open_link`): how many a client may have opened, the address of a call
//! and whether the user is asked about it, and the Git remotes of panes.
//! Moved out of `access.rs` as they stood (see the description of that
//! module, "Tools that open an address").

use std::collections::VecDeque;

use mimir_proto::control::{RefusalCode, Tool};
use tokio::time::timeout;

use super::{
    fixed, Allows, ClientInfo, Gate, Opening, Refusal, BAD_NUMBER,
    MAX_OPENED_ALL_CLIENTS_PER_MINUTE, MAX_OPENED_PER_MINUTE, NOT_A_LINK, NO_REMOTE, NO_SUCH_KIND,
    OPEN_WINDOW_MS, TOO_MANY_OPENED, UNKNOWN_FORGE, UNREADABLE_REMOTE,
};
use crate::forge;

impl Gate {
    /// Counts an attempt to open an address for this client. Refused if the
    /// client or all clients together had enough in the last minute.
    pub(super) fn count_opening(&self, client: &ClientInfo) -> Result<(), Refusal> {
        let now = (self.clock)();
        let cutoff = now.saturating_sub(OPEN_WINDOW_MS);
        let mut state = self.state();
        state.opened_all.retain(|time| *time > cutoff);
        state.opened.retain(|_, times| {
            times.retain(|time| *time > cutoff);
            !times.is_empty()
        });
        let key = (client.role.name(), client.name.clone());
        let mine = state.opened.get(&key).map_or(0, VecDeque::len);
        if mine >= MAX_OPENED_PER_MINUTE
            || state.opened_all.len() >= MAX_OPENED_ALL_CLIENTS_PER_MINUTE
        {
            return Err(fixed(RefusalCode::RateLimited, TOO_MANY_OPENED));
        }
        state.opened.entry(key).or_default().push_back(now);
        state.opened_all.push_back(now);
        Ok(())
    }

    /// Step 4b: the address of a call that opens one, and whether the user
    /// has to be asked. `None` for every other tool.
    pub(super) async fn plan_opening(&self, tool: &Tool) -> Result<Option<Opening>, Refusal> {
        match tool {
            Tool::OpenLink { url } => {
                // The rule was checked in step 4; the host is read from
                // what passes it only.
                let host = forge::address_host(url)
                    .ok_or_else(|| fixed(RefusalCode::Invalid, NOT_A_LINK))?;
                Ok(Some(self.opening_of(url.clone(), host)))
            }
            Tool::OpenReference { pane, kind, number } => {
                let remotes = self.remotes_of(&[*pane]).await;
                let Some((_, remote)) = remotes.into_iter().find(|(asked, _)| asked == pane) else {
                    // A pane isolated or closed while its remote was asked
                    // for is refused like one that is not there, before
                    // "no remote" can tell the client otherwise.
                    self.check(tool).await?;
                    return Err(fixed(RefusalCode::Invalid, NO_REMOTE));
                };
                let url = forge::reference_address(&remote, *kind, *number).map_err(|error| {
                    fixed(
                        RefusalCode::Invalid,
                        match error {
                            forge::ReferenceError::Unreadable => UNREADABLE_REMOTE,
                            forge::ReferenceError::UnknownForge => UNKNOWN_FORGE,
                            forge::ReferenceError::NoSuchKind => NO_SUCH_KIND,
                            forge::ReferenceError::Unusable => BAD_NUMBER,
                        },
                    )
                })?;
                let host = forge::address_host(&url)
                    .ok_or_else(|| fixed(RefusalCode::Invalid, NOT_A_LINK))?;
                // Mimir made the address, but the host in it is the
                // remote's, and the remote is the pane's to write: the
                // same rule as for a link.
                Ok(Some(self.opening_of(url, host)))
            }
            _ => Ok(None),
        }
    }

    /// The one rule for every address a client has opened, whichever tool
    /// names it: unasked only for a host the user allowed (a rule, which
    /// the entries then name). Everything else asks with the whole address.
    /// Who made the address decides nothing: the host of a reference comes
    /// from the Git remote of the pane, which the program in the pane can
    /// set to any host at all. A rule is a standing approval: it lets nothing
    /// through while the user has those rest (`super::machine`).
    fn opening_of(&self, url: String, host: String) -> Opening {
        let hosts = if self.standing_counts() {
            self.open_hosts()
        } else {
            Vec::new()
        };
        let rule = hosts
            .into_iter()
            .find(|rule| matches!(&rule.allows, Allows::Host(known) if *known == host))
            .map(|rule| rule.id);
        // An address without TLS is asked about also on an allowed host:
        // what it carries is readable on the way (finding T3, GF-L5).
        let plain = url.starts_with("http://");
        Opening {
            url,
            host,
            ask: rule.is_none() || plain,
            allowed_by: rule.filter(|_| !plain),
        }
    }

    /// The remotes of these panes, as far as the hosts say them in time.
    /// What comes back is held to the panes asked and to panes that are
    /// not isolated now: one that was isolated while its host was asked
    /// lends nothing.
    pub(super) async fn remotes_of(&self, panes: &[u64]) -> Vec<(u64, String)> {
        let patience = self.state().remotes_patience;
        let told = timeout(patience, self.executor.remotes(panes.to_vec()))
            .await
            .unwrap_or_default();
        told.into_iter()
            .filter(|(pane, remote)| {
                panes.contains(pane)
                    && !self.is_isolated(*pane)
                    && remote.len() <= forge::MAX_REMOTE_BYTES
            })
            .collect()
    }
}

/// Whether this is a host as an allowed host is written: in lower case,
/// labels of a-z, 0-9 and `-`, with `:port` at most. Nothing else is kept
/// or read as one.
pub(super) fn is_open_host(host: &str) -> bool {
    let (name, port) = host
        .split_once(':')
        .map_or((host, None), |(n, p)| (n, Some(p)));
    let name_fits = !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        });
    let port_fits = port.is_none_or(|port| {
        !port.is_empty()
            && port.len() <= 5
            && port.bytes().all(|byte| byte.is_ascii_digit())
            && port
                .parse::<u32>()
                .is_ok_and(|number| (1..=65535).contains(&number))
    });
    name_fits && port_fits
}
