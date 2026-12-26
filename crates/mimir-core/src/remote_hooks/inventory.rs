//! Everything of Mimir's on a host, and what a removal does to each thing
//! (finding M2 of the audit of the hooks on hosts, 25 December 2026;
//! `docs/SPEC.md`, "Was auf einem Host steht").
//!
//! "Remove" took Mimir's entries out of the settings file and this
//! device's socket out of Mimir's directory, and said nothing of the rest:
//! the backup of the settings (a copy of the user's file, for good), a
//! `~/.claude` Mimir made, the sockets of other devices, of a device id of
//! before or of a deleted profile, which `sshd` never removes and which
//! kept the directory there for ever. The host was not clean, and no page
//! said so.
//!
//! The host is asked once, with a script that changes nothing
//! (`crate::ssh::inventory`), what stands there ([`Found`]). From that, the
//! settings as they were read and the plan of the removal, [`rows`] says of
//! each thing whether it goes or stays, and why. What stays is something
//! Mimir cannot know to be its own to remove: the user's rules, a socket
//! another Mimir listens on, running sessions. [`Clear`] is what the
//! removal then takes away beside the file, read from the same rows, so
//! that the plan the user saw is the one that is carried out.

use mimir_proto::{
    HostFileAfter, HostHooksChange, HostInventory, HostThing, HostThingRow, KeptRulesWhy, StaysWhy,
};
use serde_json::Value;

use super::{hooks_of, judge, mark, HostFile, HostSettings, Planned};
use crate::claude_hooks;

/// At most this many names of sockets are told and taken: Mimir's directory
/// of a host holds one per profile and device.
pub const MAX_SOCKETS: usize = 64;

/// Whether somebody listens on a socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketLife {
    /// This device's own socket for this profile, of today's or the
    /// earlier name: a removal takes it, whoever listens.
    Own,
    /// A connect is taken: another Mimir is there.
    Live,
    /// A connect is refused: nobody listens, and nobody ever will again
    /// (`sshd` does not take a socket away when its connection ends).
    Dead,
    /// The host has nothing that could connect, or the connect failed
    /// another way.
    Unknown,
}

/// A directory of Mimir's on the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Missing,
    There,
    /// A link: not looked into.
    Link,
}

/// What the script that looks said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Mimir's directory below the home.
    pub directory: Place,
    /// The sockets in it with a name of Mimir's.
    pub sockets: Vec<(SocketLife, String)>,
    /// What else is in it.
    pub others: u32,
    /// It holds more than was looked at.
    pub more: bool,
    /// `~/.claude`.
    pub claude: Place,
    /// It holds something beside the settings file, its backup and the
    /// directories of Mimir's writes.
    pub claude_has_others: bool,
    /// Directories a write of Mimir's left beside the settings file.
    pub temporary: u32,
    /// Sessions on Mimir's tmux server.
    pub sessions: u32,
    /// Files Mimir uploaded to be pasted.
    pub uploads: u32,
}

/// A number of at most six digits.
fn number(word: &str) -> Option<u32> {
    if word.is_empty() || word.len() > 6 || !word.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    word.parse().ok()
}

/// Whether a name is one Mimir gives a socket on a host
/// ([`super::socket_name`], [`super::old_socket_name`]): `hook-….sock` of
/// letters, digits, `.`, `_` and `-`, short enough for a path.
pub fn is_socket_name(name: &str) -> bool {
    name.len() <= 80
        && name.starts_with("hook-")
        && name.ends_with(".sock")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

/// What the script that looks printed. What a host says is data and is
/// taken whole or not at all: `None` for a line that is not one of the
/// fixed ones, for lines out of their order and for anything behind `end`.
pub fn parse_found(told: &[u8]) -> Option<Found> {
    let text = std::str::from_utf8(told).ok()?;
    let mut lines = text.strip_suffix('\n')?.split('\n');
    let directory = match lines.next()? {
        "directory no" => Place::Missing,
        "directory yes" => Place::There,
        "directory link" => Place::Link,
        _ => return None,
    };
    let mut found = Found {
        directory,
        sockets: Vec::new(),
        others: 0,
        more: false,
        claude: Place::Missing,
        claude_has_others: false,
        temporary: 0,
        sessions: 0,
        uploads: 0,
    };
    // What is in Mimir's directory, up to the line about `~/.claude`.
    let claude = loop {
        let line = lines.next()?;
        if line.starts_with("claude ") {
            break line;
        }
        if directory != Place::There || found.more {
            return None;
        }
        match line.split(' ').collect::<Vec<_>>().as_slice() {
            ["other"] => found.others = found.others.checked_add(1)?,
            ["more"] => found.more = true,
            ["socket", life, name] if is_socket_name(name) => {
                let life = match *life {
                    "own" => SocketLife::Own,
                    "live" => SocketLife::Live,
                    "dead" => SocketLife::Dead,
                    "unknown" => SocketLife::Unknown,
                    _ => return None,
                };
                if found.sockets.len() >= MAX_SOCKETS {
                    return None;
                }
                found.sockets.push((life, (*name).to_owned()));
            }
            _ => return None,
        }
    };
    match claude {
        "claude no" => {}
        "claude link" => found.claude = Place::Link,
        "claude yes 0" => found.claude = Place::There,
        "claude yes 1" => {
            found.claude = Place::There;
            found.claude_has_others = true;
        }
        _ => return None,
    }
    found.temporary = number(lines.next()?.strip_prefix("temporary ")?)?;
    found.sessions = number(lines.next()?.strip_prefix("sessions ")?)?;
    found.uploads = number(lines.next()?.strip_prefix("uploads ")?)?;
    if lines.next()? != "end" || lines.next().is_some() {
        return None;
    }
    Some(found)
}

/// What a removal does with the backup of the settings file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupGoes {
    /// It stays.
    Keep,
    /// It goes if it is still byte for byte the settings file.
    IfSame,
    /// It goes: it is a file Mimir made, with Mimir's entries in it.
    Always,
}

/// What a removal takes away on the host beside the settings file and this
/// device's socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clear {
    /// Sockets nobody listens on, by their names.
    pub dead_sockets: Vec<String>,
    pub backup: BackupGoes,
    /// `~/.claude`, if it is empty then.
    pub claude_directory: bool,
}

impl Clear {
    /// Whether there is anything to take away.
    pub fn is_nothing(&self) -> bool {
        self.dead_sockets.is_empty() && self.backup == BackupGoes::Keep && !self.claude_directory
    }
}

/// How many of Mimir's rules stand in permissions shown as JSON.
fn rules_in(shown: Option<&str>) -> u32 {
    let Some(Ok(permissions)) = shown.map(serde_json::from_str::<Value>) else {
        return 0;
    };
    let deny = permissions.get("deny").and_then(Value::as_array);
    let rules = crate::guard::DENY_RULES
        .into_iter()
        .filter(|rule| deny.is_some_and(|deny| deny.iter().any(|one| one.as_str() == Some(rule))))
        .count();
    u32::try_from(rules).unwrap_or(u32::MAX)
}

/// What the removal does with the backup, from the settings as read and
/// the plan.
fn backup_goes(
    settings: &HostSettings,
    planned: &Planned,
) -> Option<(BackupGoes, Option<StaysWhy>)> {
    match &settings.backup {
        HostFile::Missing => None,
        HostFile::Regular(backup) => {
            // The file as the plan leaves it.
            let after = match planned.plan.file_after {
                HostFileAfter::Unchanged => settings.file.bytes(),
                HostFileAfter::Removed => None,
                HostFileAfter::Written | HostFileAfter::Restored => planned.after.as_deref(),
            };
            Some(if after == Some(backup.as_slice()) {
                (BackupGoes::IfSame, None)
            } else if claude_hooks::has_entries_of_mimir(backup) {
                (BackupGoes::Always, None)
            } else {
                (BackupGoes::Keep, Some(StaysWhy::DiffersFromFile))
            })
        }
        HostFile::Link(_) | HostFile::LinkOther | HostFile::DirectoryLink => {
            Some((BackupGoes::Keep, Some(StaysWhy::Link)))
        }
        _ => Some((BackupGoes::Keep, Some(StaysWhy::NotKnownWhose))),
    }
}

/// Everything of Mimir's on the host with what this removal does to each
/// thing. `planned` is the plan of a removal made from `settings`.
pub fn rows(
    found: &Found,
    settings: &HostSettings,
    planned: &Planned,
    noted: bool,
) -> HostInventory {
    debug_assert_eq!(planned.plan.change, HostHooksChange::Remove);
    let mut rows = Vec::new();
    let mut push = |thing, count: u32, name: Option<&str>, stays: Option<StaysWhy>| {
        if count > 0 {
            rows.push(HostThingRow {
                thing,
                count,
                name: name.map(str::to_owned),
                stays,
            });
        }
    };
    // The entries in the settings file: the plan takes every one.
    let hooks = hooks_of(judge(&settings.file).object.as_ref());
    let kinds = mark::count_kinds(&hooks);
    push(HostThing::ReportingEntries, kinds.report, None, None);
    push(HostThing::CheckingEntries, kinds.check, None, None);
    push(HostThing::RecordingEntries, kinds.record, None, None);
    // The rules: what the plan takes, and what it leaves and why.
    let before = rules_in(planned.plan.permissions_before.as_deref());
    let after = rules_in(planned.plan.permissions_after.as_deref());
    push(
        HostThing::DenyRules,
        before.saturating_sub(after),
        None,
        None,
    );
    if let Some(kept) = &planned.plan.kept_rules {
        let why = match kept.why {
            KeptRulesWhy::YoursBefore => StaysWhy::YoursBefore,
            KeptRulesWhy::NotKnown => StaysWhy::NotKnownWhose,
        };
        let count = u32::try_from(kept.rules.len()).unwrap_or(u32::MAX);
        push(HostThing::DenyRules, count, None, Some(why));
    }
    // Mimir's note of whose rules stood there goes with a removal.
    push(HostThing::RulesNote, u32::from(noted), None, None);
    let backup = backup_goes(settings, planned);
    if let Some((_, stays)) = backup {
        push(HostThing::Backup, 1, None, stays);
    }
    push(
        HostThing::TemporaryCopies,
        found.temporary,
        None,
        Some(StaysWhy::GoesLater),
    );
    // `~/.claude` is Mimir's to take only where nothing but Mimir's things
    // is in it and all of them go: then Mimir made it, or it is empty.
    let backup_stays = backup.is_some_and(|(goes, _)| goes == BackupGoes::Keep);
    let claude_goes = found.claude == Place::There
        && !found.claude_has_others
        && found.temporary == 0
        && !backup_stays
        && planned.plan.file_after == HostFileAfter::Removed;
    if claude_goes {
        push(HostThing::ClaudeDirectory, 1, None, None);
    }
    // Mimir's directory and what is in it.
    let mut stays_inside = found.more || found.others > 0;
    for (life, name) in &found.sockets {
        let (thing, stays) = match life {
            SocketLife::Own => (HostThing::OwnSocket, None),
            SocketLife::Dead => (HostThing::OtherSocket, None),
            SocketLife::Live => (HostThing::OtherSocket, Some(StaysWhy::SomebodyListens)),
            SocketLife::Unknown => (HostThing::OtherSocket, Some(StaysWhy::CannotAsk)),
        };
        stays_inside |= stays.is_some();
        push(thing, 1, Some(name), stays);
    }
    push(
        HostThing::ForeignInDirectory,
        found.others,
        None,
        Some(StaysWhy::NotMimirs),
    );
    match found.directory {
        Place::Missing => {}
        Place::Link => push(HostThing::SocketDirectory, 1, None, Some(StaysWhy::Link)),
        Place::There => push(
            HostThing::SocketDirectory,
            1,
            None,
            stays_inside.then_some(StaysWhy::NotEmpty),
        ),
    }
    push(
        HostThing::Sessions,
        found.sessions,
        None,
        Some(StaysWhy::RunningWork),
    );
    push(
        HostThing::Uploads,
        found.uploads,
        None,
        Some(StaysWhy::GoesLater),
    );
    HostInventory {
        rows,
        more: found.more,
    }
}

/// What the removal with this inventory takes away beside the file: read
/// from the rows the user saw, and from nothing else.
pub fn clear_of(inventory: &HostInventory, settings_backup: BackupGoes) -> Clear {
    let goes = |thing: HostThing| {
        inventory
            .rows
            .iter()
            .any(|row| row.thing == thing && row.stays.is_none())
    };
    Clear {
        dead_sockets: inventory
            .rows
            .iter()
            .filter(|row| row.thing == HostThing::OtherSocket && row.stays.is_none())
            .filter_map(|row| row.name.clone())
            .filter(|name| is_socket_name(name))
            .take(MAX_SOCKETS)
            .collect(),
        backup: if goes(HostThing::Backup) {
            settings_backup
        } else {
            BackupGoes::Keep
        },
        claude_directory: goes(HostThing::ClaudeDirectory),
    }
}

/// The inventory of a removal with what it clears: [`rows`] and
/// [`clear_of`] from one reading.
pub fn for_removal(
    found: &Found,
    settings: &HostSettings,
    planned: &Planned,
    noted: bool,
) -> (HostInventory, Clear) {
    let inventory = rows(found, settings, planned, noted);
    let backup = backup_goes(settings, planned).map_or(BackupGoes::Keep, |(goes, _)| goes);
    let clear = clear_of(&inventory, backup);
    (inventory, clear)
}

#[cfg(test)]
mod tests {
    use super::super::{plan, plan_checked, Checking, HookSender};
    use super::*;
    use mimir_proto::ssh::HostAgents;
    use mimir_proto::HookSenderKind;

    const HOME: &str = "/home/agent";

    fn perl() -> HookSender {
        HookSender {
            kind: HookSenderKind::Perl,
            path: "/usr/bin/perl".to_owned(),
        }
    }

    fn settings(file: HostFile, backup: HostFile) -> HostSettings {
        HostSettings {
            home: HOME.to_owned(),
            claude_found: true,
            file,
            backup,
        }
    }

    /// A host after a setup with checking over this file.
    fn set_up(start: HostFile) -> HostSettings {
        let before = settings(start.clone(), HostFile::Missing);
        let planned = plan_checked(
            "p",
            "t",
            HostHooksChange::SetUp,
            &before,
            Some(&perl()),
            Checking::With(&perl(), HostAgents::Personal),
        )
        .expect("a plan");
        settings(HostFile::Regular(planned.after.expect("a file")), start)
    }

    fn found(told: &str) -> Found {
        parse_found(told.as_bytes()).expect("an answer")
    }

    fn row(inventory: &HostInventory, thing: HostThing) -> Vec<&HostThingRow> {
        inventory
            .rows
            .iter()
            .filter(|row| row.thing == thing)
            .collect()
    }

    const OWN: &str = "hook-0123456789abcdef-aaaaaaaaaaaaaaaa.sock";
    const DEAD: &str = "hook-0123456789abcdef-bbbbbbbbbbbbbbbb.sock";
    const LIVE: &str = "hook-fedcba9876543210-cccccccccccccccc.sock";

    /// Finding M2, the host of the audit: Mimir made the file, two other
    /// sockets are left, one of them dead. Guards [`rows`] and
    /// [`clear_of`]: the dead socket and `~/.claude` go, the live one keeps
    /// the directory, and the plan says both. With the arm
    /// `SocketLife::Dead` answered like `Live` (nothing but this device's
    /// socket is ever taken, as before), `clear.dead_sockets` is empty.
    #[test]
    fn a_removal_says_what_goes_and_what_stays_and_takes_what_nobody_uses() {
        let host = set_up(HostFile::Missing);
        let removal = plan("p", "t", HostHooksChange::Remove, &host, None).expect("a plan");
        assert_eq!(removal.plan.file_after, HostFileAfter::Removed);
        let told = format!(
            "directory yes\nsocket own {OWN}\nsocket dead {DEAD}\nsocket live {LIVE}\n\
             claude yes 0\ntemporary 0\nsessions 2\nuploads 3\nend\n"
        );
        let (inventory, clear) = for_removal(&found(&told), &host, &removal, false);
        for thing in [
            HostThing::ReportingEntries,
            HostThing::CheckingEntries,
            HostThing::DenyRules,
            HostThing::ClaudeDirectory,
            HostThing::OwnSocket,
        ] {
            let rows = row(&inventory, thing);
            assert_eq!(rows.len(), 1, "{thing:?}");
            assert_eq!(rows[0].stays, None, "{thing:?}");
        }
        let rules = row(&inventory, HostThing::DenyRules);
        assert_eq!(rules[0].count, 16);
        let sockets = row(&inventory, HostThing::OtherSocket);
        assert_eq!(sockets.len(), 2);
        assert_eq!(
            (sockets[0].name.as_deref(), sockets[0].stays),
            (Some(DEAD), None)
        );
        assert_eq!(
            (sockets[1].name.as_deref(), sockets[1].stays),
            (Some(LIVE), Some(StaysWhy::SomebodyListens))
        );
        let directory = row(&inventory, HostThing::SocketDirectory);
        assert_eq!(directory[0].stays, Some(StaysWhy::NotEmpty));
        assert_eq!(
            row(&inventory, HostThing::Sessions)[0].stays,
            Some(StaysWhy::RunningWork)
        );
        assert_eq!(row(&inventory, HostThing::Sessions)[0].count, 2);
        assert_eq!(
            row(&inventory, HostThing::Uploads)[0].stays,
            Some(StaysWhy::GoesLater)
        );
        assert!(inventory.leaves_something());
        assert_eq!(
            clear,
            Clear {
                dead_sockets: vec![DEAD.to_owned()],
                backup: BackupGoes::Keep,
                claude_directory: true,
            }
        );
        // With nothing but this device's socket, everything goes.
        let alone = format!(
            "directory yes\nsocket own {OWN}\nclaude yes 0\ntemporary 0\nsessions 0\nuploads 0\nend\n"
        );
        let (inventory, _) = for_removal(&found(&alone), &host, &removal, false);
        assert!(!inventory.leaves_something());
    }

    /// The backup goes where the file is again what it holds, and stays
    /// with its reason where the file changed since; the user's own rules
    /// stay and are named. A `~/.claude` with anything else in it is the
    /// user's and is not listed.
    #[test]
    fn the_backup_goes_only_where_it_is_the_file_again() {
        let own = br#"{"model":"opus","permissions":{"deny":["Read(~/.ssh/**)"]}}"#.to_vec();
        let host = set_up(HostFile::Regular(own.clone()));
        let removal = plan("p", "t", HostHooksChange::Remove, &host, None).expect("a plan");
        assert_eq!(removal.plan.file_after, HostFileAfter::Restored);
        let told = "directory no\nclaude yes 1\ntemporary 1\nsessions 0\nuploads 0\nend\n";
        let (inventory, clear) = for_removal(&found(told), &host, &removal, false);
        assert_eq!(row(&inventory, HostThing::Backup)[0].stays, None);
        assert_eq!(clear.backup, BackupGoes::IfSame);
        assert!(!clear.claude_directory);
        assert!(row(&inventory, HostThing::ClaudeDirectory).is_empty());
        let rules = row(&inventory, HostThing::DenyRules);
        assert_eq!((rules[0].count, rules[0].stays), (15, None));
        assert_eq!(
            (rules[1].count, rules[1].stays),
            (1, Some(StaysWhy::YoursBefore))
        );
        assert_eq!(
            row(&inventory, HostThing::TemporaryCopies)[0].stays,
            Some(StaysWhy::GoesLater)
        );
        // The user changed the file since the setup: the backup is their
        // settings of before, and stays.
        let HostFile::Regular(bytes) = &host.file else {
            panic!("a file");
        };
        let mut changed: Value = serde_json::from_slice(bytes).unwrap();
        changed["model"] = Value::from("sonnet");
        let later = settings(
            HostFile::Regular(serde_json::to_vec(&changed).unwrap()),
            host.backup.clone(),
        );
        let removal = plan("p", "t", HostHooksChange::Remove, &later, None).expect("a plan");
        let (inventory, clear) = for_removal(&found(told), &later, &removal, false);
        assert_eq!(
            row(&inventory, HostThing::Backup)[0].stays,
            Some(StaysWhy::DiffersFromFile)
        );
        assert_eq!(clear.backup, BackupGoes::Keep);
    }

    /// What a host says is read strictly, and a name that is not Mimir's
    /// is never taken for a socket to remove.
    #[test]
    fn what_the_host_says_of_itself_is_taken_whole_or_not_at_all() {
        let whole = "directory link\nclaude no\ntemporary 0\nsessions 0\nuploads 0\nend\n";
        assert_eq!(found(whole).directory, Place::Link);
        for told in [
            "",
            "directory yes\n",
            "directory maybe\nclaude no\ntemporary 0\nsessions 0\nuploads 0\nend\n",
            // A socket in a directory that is not there, or a link.
            "directory no\nsocket dead hook-a.sock\nclaude no\ntemporary 0\nsessions 0\nuploads 0\nend\n",
            // A name that leaves the directory, and one that is not Mimir's.
            "directory yes\nsocket dead hook-/../x.sock\nclaude no\ntemporary 0\nsessions 0\nuploads 0\nend\n",
            "directory yes\nsocket dead agent.sock\nclaude no\ntemporary 0\nsessions 0\nuploads 0\nend\n",
            "directory yes\nsocket gone hook-a.sock\nclaude no\ntemporary 0\nsessions 0\nuploads 0\nend\n",
            "directory yes\nclaude yes 2\ntemporary 0\nsessions 0\nuploads 0\nend\n",
            "directory yes\nclaude no\ntemporary x\nsessions 0\nuploads 0\nend\n",
            "directory yes\nclaude no\ntemporary 0\nsessions 0\nuploads 0\n",
            "directory yes\nclaude no\ntemporary 0\nsessions 0\nuploads 0\nend\nmore\n",
            "directory yes\nmore\nother\nclaude no\ntemporary 0\nsessions 0\nuploads 0\nend\n",
        ] {
            assert_eq!(parse_found(told.as_bytes()), None, "{told}");
        }
        assert!(is_socket_name(OWN));
        assert!(is_socket_name("hook-0123456789abcdef0123456789abcdef.sock"));
        for name in [
            "hook-.sock/x",
            "hook-a b.sock",
            "x-hook-a.sock",
            "hook-a.sock.bak",
        ] {
            assert!(!is_socket_name(name), "{name}");
        }
        // A row whose name was changed on the way is not cleared.
        let inventory = HostInventory {
            rows: vec![HostThingRow {
                thing: HostThing::OtherSocket,
                count: 1,
                name: Some("../../.ssh/authorized_keys".to_owned()),
                stays: None,
            }],
            more: false,
        };
        assert!(clear_of(&inventory, BackupGoes::Keep).is_nothing());
    }
}
