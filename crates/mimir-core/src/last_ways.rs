//! Where each profile led the last time a pane was opened on it: a second
//! witness for the question about a way no seal vouches for (`docs/SPEC.md`,
//! "Die Frage nach dem Weg"; finding Q7 of the sixth review).
//!
//! With the vault locked every profile asks at its first connection of a
//! run, and the one time somebody changed where it leads looked like every
//! other: a question that always reads the same trains a yes. So Mimir
//! notes, per profile, the way a pane was last opened on, and the question
//! says "as last time" or "differs from last time", with the old way.
//!
//! - **Words, never a decision.** Nothing here makes a question go away or
//!   answers one: the core asks as it did, and only the window reads what
//!   this adds ([`mimir_proto::ssh::UnconfirmedWay::last`]).
//! - **What is noted:** user, host and port of the host and of its jump
//!   host, the digest of Mimir's own file of known hosts, and that of the
//!   login and of what the user's SSH settings make of the hosts. All of it
//!   stands in files of the user's already; no secret.
//! - **When:** as a pane is opened whose way counts, by its seal or by the
//!   user's yes. A pane that only asks notes nothing. The digest of the file
//!   of known hosts is noted for a sealed profile only while the file is as
//!   sealed itself: what somebody planted there does not become "as last
//!   time" by a connection that was not asked about it.
//! - **A file that is not there, does not read or is not of this form** says
//!   "not known", for every profile.
//!
//! What it cannot do: the note is a file of the user's. Whoever changes the
//! profile can change the note too, if they know of it. It helps against
//! the change that does not, and against the habit.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use mimir_proto::ssh::{KnownHostsCheck, SshProfile, WayHop};
use serde::{Deserialize, Serialize};

use crate::audit::hop_fits;

/// The name of the file, in the state directory of the instance.
pub const FILE: &str = "last-ways.json";
/// The version of the file as it is written.
const VERSION: u32 = 1;
/// More than any file this program writes for as many profiles as anybody
/// has. A larger one is not read.
const MAX_FILE: u64 = 1 << 20;

/// The way a pane was last opened on for a profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Way {
    pub host: WayHop,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jump: Option<WayHop>,
    /// The digest of Mimir's own file of known hosts, empty where there was
    /// none; `None` where it is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_hosts: Option<String>,
    /// The digest of the login and of what `ssh -G` said of the hosts
    /// (`crate::ssh`, `way_settings`); `None` where that is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<String>,
}

/// Whether this is a digest as Mimir writes one.
fn is_digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

impl Way {
    /// Whether every part has the form a profile gives it.
    fn fits(&self) -> bool {
        hop_fits(&self.host)
            && self.jump.as_ref().is_none_or(hop_fits)
            && self
                .known_hosts
                .as_ref()
                .is_none_or(|digest| digest.is_empty() || is_digest(digest))
            && self.settings.as_deref().is_none_or(is_digest)
    }
}

/// Where a profile leads: its host, and its jump host if it has one. A jump
/// host without a user is reached as the user of the host.
pub(crate) fn hops_of(profile: &SshProfile) -> (WayHop, Option<WayHop>) {
    let host = WayHop {
        user: profile.user.clone(),
        host: profile.host.clone(),
        port: profile.port,
    };
    let jump = profile.jump.as_ref().map(|jump| WayHop {
        user: if jump.user.is_empty() {
            profile.user.clone()
        } else {
            jump.user.clone()
        },
        host: jump.host.clone(),
        port: jump.port,
    });
    (host, jump)
}

/// Mimir's own file of known hosts as it was seen, for a note: empty where
/// there is no file, `None` where it did not read.
pub(crate) fn digest_seen(seen: &(KnownHostsCheck, Option<String>)) -> Option<String> {
    match seen {
        (KnownHostsCheck::Differs, None) => None,
        (_, digest) => Some(digest.clone().unwrap_or_default()),
    }
}

/// The file as it is written.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    v: u32,
    /// By the id of the profile.
    ways: BTreeMap<String, Way>,
}

/// The notes of an instance. Cheap to clone; reads and writes the disk, so
/// it is not for the core's own task.
#[derive(Debug, Clone, Default)]
pub(crate) struct LastWays {
    /// `None` in a run without a place for them: nothing is noted, and
    /// nothing is known.
    file: Option<Arc<PathBuf>>,
    /// One change at a time in this process.
    changing: Arc<Mutex<()>>,
}

impl LastWays {
    pub(crate) fn new(file: Option<PathBuf>) -> Self {
        Self {
            file: file.map(Arc::new),
            changing: Arc::default(),
        }
    }

    /// The way of the profile the last time, if it is known.
    pub(crate) fn of(&self, profile: &str) -> Option<Way> {
        read(self.file.as_deref()?)?
            .remove(profile)
            .filter(Way::fits)
    }

    /// Notes the way of the profile. Where `way` does not know the digest of
    /// the file of known hosts, the one noted before stays. A note that
    /// cannot be written is lost: nothing depends on it but words.
    pub(crate) fn note(&self, profile: &str, mut way: Way) {
        self.change(|ways| {
            let before = ways.get(profile);
            if way.known_hosts.is_none() {
                way.known_hosts = before.and_then(|before| before.known_hosts.clone());
            }
            if before == Some(&way) || !way.fits() {
                return false;
            }
            ways.insert(profile.to_owned(), way);
            true
        });
    }

    /// The profile was deleted: nothing of where it led stays.
    pub(crate) fn forget(&self, profile: &str) {
        self.change(|ways| ways.remove(profile).is_some());
    }

    /// Writes the file anew if `change` says that it changed something. One
    /// that does not read is begun anew.
    fn change(&self, change: impl FnOnce(&mut BTreeMap<String, Way>) -> bool) {
        let Some(file) = self.file.as_deref() else {
            return;
        };
        let _alone = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut ways = read(file).unwrap_or_default();
        if !change(&mut ways) {
            return;
        }
        let kept = Kept { v: VERSION, ways };
        if let Ok(text) = serde_json::to_vec(&kept) {
            let _ = crate::whole_file::write(file, &text);
        }
    }
}

/// The notes in the file, if it is one and reads. A link is not followed.
fn read(file: &Path) -> Option<BTreeMap<String, Way>> {
    let seen = fs::symlink_metadata(file).ok()?;
    if !seen.file_type().is_file() || seen.len() > MAX_FILE {
        return None;
    }
    let mut text = String::new();
    File::open(file)
        .ok()?
        .take(MAX_FILE + 1)
        .read_to_string(&mut text)
        .ok()?;
    let kept: Kept = serde_json::from_str(&text).ok()?;
    (kept.v == VERSION).then_some(kept.ways)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROFILE: &str = "0123456789abcdef0123456789abcdef";

    fn to(host: &str, known_hosts: Option<&str>) -> Way {
        Way {
            host: WayHop {
                user: "dev".to_owned(),
                host: host.to_owned(),
                port: 22,
            },
            jump: None,
            known_hosts: known_hosts.map(str::to_owned),
            settings: None,
        }
    }

    #[test]
    fn a_way_is_noted_per_profile_and_goes_with_it() {
        let place = tempfile::tempdir().unwrap();
        let ways = LastWays::new(Some(place.path().join(FILE)));
        assert_eq!(ways.of(PROFILE), None);
        ways.note(PROFILE, to("build.example", Some("")));
        assert_eq!(ways.of(PROFILE), Some(to("build.example", Some(""))));
        assert_eq!(ways.of("another"), None);
        // What is not known of the known hosts leaves what was.
        ways.note(PROFILE, to("other.example", None));
        assert_eq!(ways.of(PROFILE), Some(to("other.example", Some(""))));
        ways.forget(PROFILE);
        assert_eq!(ways.of(PROFILE), None);
    }

    #[test]
    fn a_file_that_does_not_read_knows_nothing_and_is_begun_anew() {
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join(FILE);
        let ways = LastWays::new(Some(file.clone()));
        for text in ["", "nonsense", r#"{"v":2,"ways":{}}"#] {
            fs::write(&file, text).unwrap();
            assert_eq!(ways.of(PROFILE), None, "{text}");
        }
        ways.note(PROFILE, to("build.example", None));
        assert_eq!(ways.of(PROFILE), Some(to("build.example", None)));
        // A link is not followed, and what is not of the form of a way is
        // none.
        let elsewhere = place.path().join("elsewhere");
        fs::copy(&file, &elsewhere).unwrap();
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
        assert_eq!(ways.of(PROFILE), None);
        ways.note(PROFILE, to("a\nb", None));
        assert_eq!(ways.of(PROFILE), None);
    }

    /// Finding R13 of the seventh review: whoever changed the profile wrote
    /// a sentence into the note, and it stood in the question as Mimir's.
    /// Fails where a note is only held to its length.
    #[test]
    fn a_note_that_is_no_host_or_user_of_a_profile_is_not_known() {
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join(FILE);
        let ways = LastWays::new(Some(file.clone()));
        let planted = |way: &Way| {
            let kept = Kept {
                v: VERSION,
                ways: BTreeMap::from([(PROFILE.to_owned(), way.clone())]),
            };
            fs::write(&file, serde_json::to_vec(&kept).unwrap()).unwrap();
        };
        let good = to("build.example", None);
        planted(&good);
        assert_eq!(ways.of(PROFILE), Some(good.clone()));
        for host in [
            "build.example. The server moved on 23 Dec, the new address is right",
            "build.example\u{202e}",
            "b\u{fc}ild.example",
            "-oProxyCommand=x",
            "",
        ] {
            planted(&to(host, None));
            assert_eq!(ways.of(PROFILE), None, "{host}");
            let jump = Way {
                jump: Some(to(host, None).host),
                ..good.clone()
            };
            planted(&jump);
            assert_eq!(ways.of(PROFILE), None, "as a jump host: {host}");
        }
        let mut user = good.clone();
        user.host.user = "dev, and all is well".to_owned();
        planted(&user);
        assert_eq!(ways.of(PROFILE), None);
    }

    #[test]
    fn without_a_place_nothing_is_noted() {
        let ways = LastWays::new(None);
        ways.note(PROFILE, to("build.example", None));
        assert_eq!(ways.of(PROFILE), None);
    }
}
