//! How the checking entry on each SSH host stands against its profile, for
//! the overview (docs/SPEC.md, "Was der prüfende Hook auf einem Host tut";
//! finding S4 of the second review of 24 December 2026).
//!
//! The window asks the core, which compares what it last read on the host
//! with what a setup would write now ([`mimir_proto::HostCheckEntry`]). The
//! window compares nothing itself and reads no host.

use std::collections::BTreeMap;

use mimir_proto::HostCheckEntry;

use super::super::Workspace;

impl Workspace {
    /// What the core said last of the checking entry on each SSH host of
    /// the panes, by the name of the host in the sidebar. A host the core
    /// said nothing about is left out.
    pub(super) fn check_entries_by_host(&self) -> BTreeMap<String, HostCheckEntry> {
        let mut entries = BTreeMap::new();
        for (host, panes) in self.panes_by_host().into_iter().skip(1) {
            let entry = panes.iter().find_map(|pane| {
                let profile = self.pane_profiles.get(pane)?;
                let checking = self.host_hooks.checks.get(profile)?;
                // Any part of Mimir's hooks that stands otherwise on the
                // host than the profile says is told the same way: the tag
                // sends the user to the page "Hooks" (finding H1 of the
                // audit of 25 December 2026).
                if checking.standing.differs() && !checking.entry.differs() {
                    return Some(HostCheckEntry::Other);
                }
                // A file that cannot be read says nothing of the entry,
                // whatever was read before it (finding HT-M1).
                if checking.standing.read != mimir_proto::HostFileRead::Read {
                    return Some(HostCheckEntry::Unknown);
                }
                Some(checking.entry)
            });
            if let Some(entry) = entry {
                entries.insert(host, entry);
            }
        }
        entries
    }
}
