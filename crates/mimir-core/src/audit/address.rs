//! What the log holds of an address a client opened or wanted to open:
//! where it leads, and nothing it carries (`docs/SPEC.md`, "Werkzeuge, die
//! Adressen öffnen").
//!
//! The log is plain text any program of the user can read, and paths and
//! queries carry tokens. So an entry has no place for an address as text:
//! its field is a [`LoggedAddress`], and the one way to make one keeps the
//! scheme, the host and the port, and whether there was a path or a query.

use serde_json::{Map, Value};

/// Where an address leads, or that it is none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggedAddress(Said);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Said {
    Leads {
        /// `https://example.org:8443`.
        site: String,
        path: bool,
        query: bool,
    },
    /// Not an address the rule for links lets through: its length in bytes.
    Unreadable(u64),
}

/// The keys of a line.
const ADDRESS: &str = "address";
const HAS_PATH: &str = "has_path";
const HAS_QUERY: &str = "has_query";
const UNREADABLE: &str = "address_unreadable";

impl LoggedAddress {
    /// What the log may hold of this address.
    pub fn of(address: &str) -> Self {
        let leads = || {
            // `None` for whatever the rule for links refuses, a user or a
            // password before the host among it.
            let host = crate::forge::address_host(address)?;
            let (scheme, rest) = address.split_once("://")?;
            let after = rest.find(['/', '?', '#']).map_or("", |at| &rest[at..]);
            let before_fragment = after.split('#').next().unwrap_or_default();
            let (path, query) = match before_fragment.split_once('?') {
                Some((path, _)) => (path, true),
                None => (before_fragment, false),
            };
            Some(Said::Leads {
                site: format!("{scheme}://{host}"),
                path: path.len() > 1,
                query,
            })
        };
        let length = u64::try_from(address.len()).unwrap_or(u64::MAX);
        Self(leads().unwrap_or(Said::Unreadable(length)))
    }

    /// Scheme, host and port; `None` for one that was no address.
    pub fn site(&self) -> Option<&str> {
        match &self.0 {
            Said::Leads { site, .. } => Some(site),
            Said::Unreadable(_) => None,
        }
    }

    pub fn has_path(&self) -> bool {
        matches!(self.0, Said::Leads { path: true, .. })
    }

    pub fn has_query(&self) -> bool {
        matches!(self.0, Said::Leads { query: true, .. })
    }

    /// The length in bytes of one that was no address.
    pub fn unreadable_bytes(&self) -> Option<u64> {
        match self.0 {
            Said::Unreadable(bytes) => Some(bytes),
            Said::Leads { .. } => None,
        }
    }

    /// Its part of a line, with the comma before it.
    pub(super) fn encode(&self) -> Option<String> {
        Some(match &self.0 {
            Said::Leads { site, path, query } => {
                let site = serde_json::to_string(site).ok()?;
                let path = if *path { r#","has_path":true"# } else { "" };
                let query = if *query { r#","has_query":true"# } else { "" };
                format!(r#","{ADDRESS}":{site}{path}{query}"#)
            }
            Said::Unreadable(bytes) => format!(r#","{UNREADABLE}":{bytes}"#),
        })
    }

    /// Takes its part out of the fields of a line. The outer `None` for a
    /// line that is damaged there.
    ///
    /// An earlier Mimir wrote the whole address: of such a line only what
    /// would be written today is handed on.
    pub(super) fn decode(fields: &mut Map<String, Value>) -> Option<Option<Self>> {
        // Written only as `true`.
        let mut mark = |key: &str| match fields.remove(key) {
            None => Some(false),
            Some(Value::Bool(true)) => Some(true),
            Some(_) => None,
        };
        let (path, query) = (mark(HAS_PATH)?, mark(HAS_QUERY)?);
        match (fields.remove(ADDRESS), fields.remove(UNREADABLE)) {
            (None, None) if !path && !query => Some(None),
            (None, Some(bytes)) if !path && !query => {
                Some(Some(Self(Said::Unreadable(bytes.as_u64()?))))
            }
            (Some(Value::String(text)), None) if super::is_address(&text) => {
                let read = Self::of(&text);
                if !path && !query {
                    return Some(Some(read));
                }
                // Beside the marks stands the site and nothing behind it.
                let Said::Leads {
                    site,
                    path: false,
                    query: false,
                } = read.0
                else {
                    return None;
                };
                Some(Some(Self(Said::Leads { site, path, query })))
            }
            _ => None,
        }
    }
}
