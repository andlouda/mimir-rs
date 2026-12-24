//! A secret that was kept for one host never reaches another (review of the
//! patch for chains, S12): what is asked before a profile is saved.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use mimir_proto::ssh::{HopAt, SshJump, SshProfile};
use mimir_proto::SecretSlot;

use super::*;
use crate::secrets::{Secret, SecretError};

const PROFILE: &str = "0123456789abcdef0123456789abcdef";

/// A source in memory that can be locked, as the vault: it still says what
/// it keeps then, and deletes nothing. Or one that cannot say what it keeps.
#[derive(Default)]
struct Source {
    kept: Mutex<BTreeMap<String, Vec<u8>>>,
    locked: bool,
    silent: bool,
}

impl Source {
    fn with(slots: &[SecretSlot]) -> Self {
        let source = Self::default();
        for slot in slots {
            let name = secret_id(PROFILE, *slot).unwrap();
            source
                .kept
                .lock()
                .unwrap()
                .insert(name.as_str().to_owned(), b"made up".to_vec());
        }
        source
    }

    fn slots(&self) -> Vec<SecretSlot> {
        let kept: Vec<SecretId> = self
            .kept
            .lock()
            .unwrap()
            .keys()
            .filter_map(|name| SecretId::new(name))
            .collect();
        kept_of(&kept, PROFILE)
    }
}

impl SecretSource for Source {
    fn name(&self) -> &'static str {
        "test"
    }

    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        let kept = self.kept.lock().unwrap();
        Ok(kept
            .get(id.as_str())
            .map(|bytes| Secret::new(bytes.clone())))
    }

    fn put(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        let mut kept = self.kept.lock().unwrap();
        kept.insert(id.as_str().to_owned(), secret.expose().to_vec());
        Ok(())
    }

    fn delete(&self, id: &SecretId) -> Result<bool, SecretError> {
        if self.locked {
            return Err(SecretError::Locked);
        }
        Ok(self.kept.lock().unwrap().remove(id.as_str()).is_some())
    }

    fn kept(&self) -> Result<Vec<SecretId>, SecretError> {
        if self.silent {
            return Err(SecretError::Locked);
        }
        let kept = self.kept.lock().unwrap();
        Ok(kept.keys().filter_map(|name| SecretId::new(name)).collect())
    }
}

fn hop(host: &str, slot: u8) -> SshJump {
    SshJump {
        host: host.to_owned(),
        slot,
        ..SshJump::default()
    }
}

fn with(jumps: Vec<SshJump>) -> SshProfile {
    SshProfile {
        id: PROFILE.to_owned(),
        host: "target.example".to_owned(),
        user: "dev".to_owned(),
        jumps,
        ..SshProfile::default()
    }
}

type Sources = Vec<Result<Arc<dyn SecretSource>, SecretError>>;

fn one(source: Arc<Source>) -> Sources {
    let source: Arc<dyn SecretSource> = source;
    vec![Ok(source)]
}

#[test]
fn a_hop_is_new_at_its_place_where_the_profile_reached_another_host_there() {
    let before = with(vec![hop("one.example", 1), hop("two.example", 2)]);
    let places = |wanted: &SshProfile| new_at_their_place(Some(&before), wanted);
    // As it was, and moved: nothing is new.
    assert!(places(&before).is_empty());
    let moved = with(vec![hop("two.example", 2), hop("one.example", 1)]);
    assert!(places(&moved).is_empty());
    // Another host, another port, another user at the same place.
    let other_host = with(vec![hop("evil.example", 1), hop("two.example", 2)]);
    assert_eq!(places(&other_host), [(0, 1)]);
    let other_port = with(vec![
        hop("one.example", 1),
        SshJump {
            port: 2222,
            ..hop("two.example", 2)
        },
    ]);
    assert_eq!(places(&other_port), [(1, 2)]);
    let other_user = with(vec![
        SshJump {
            user: "root".to_owned(),
            ..hop("one.example", 1)
        },
        hop("two.example", 2),
    ]);
    assert_eq!(places(&other_user), [(0, 1)]);
    // A hop without a user is reached as the user of the target: another
    // user there is another login at every such hop.
    let mut other_target_user = before.clone();
    other_target_user.user = "ops".to_owned();
    assert_eq!(places(&other_target_user), [(0, 1), (1, 2)]);
    // A place the profile had no hop at, and a profile that was not there.
    let one_more = with(vec![hop("one.example", 1), hop("three.example", 3)]);
    assert_eq!(places(&one_more), [(1, 3)]);
    assert_eq!(new_at_their_place(None, &before), [(0, 1), (1, 2)]);
}

/// The scenario of the review: the hop at place 1 is removed while the
/// vault is locked, so its secret stays. A new hop that names place 1 (a
/// form that ran out of free places, or a profile written by hand) would be
/// given the password of the old one.
///
/// Fails where a profile with a hop that is new at its place is let through
/// although the secret of that place is still kept, or cannot be asked
/// about.
#[test]
fn a_new_host_at_a_place_whose_secret_could_not_be_removed_is_not_saved() {
    let before = with(vec![hop("two.example", 2)]);
    let wanted = with(vec![hop("new.example", 1), hop("two.example", 2)]);
    let refused = Err(Left::Hop(HopAt {
        number: 1,
        host: "new.example".to_owned(),
    }));

    // Locked: it says what it keeps and deletes nothing.
    let locked = Arc::new(Source {
        locked: true,
        ..Source::with(&[SecretSlot::Jump, SecretSlot::Hop(2)])
    });
    assert_eq!(
        clear_for_changed_hops(&one(locked.clone()), Some(&before), &wanted),
        refused
    );
    assert_eq!(locked.slots(), [SecretSlot::Jump, SecretSlot::Hop(2)]);

    // It cannot say what it keeps: not known is not allowed.
    let silent = Arc::new(Source {
        silent: true,
        ..Source::default()
    });
    assert_eq!(
        clear_for_changed_hops(&one(silent), Some(&before), &wanted),
        refused
    );
    // A source that is not there at all.
    let missing: Sources = vec![Err(SecretError::Locked)];
    assert_eq!(
        clear_for_changed_hops(&missing, Some(&before), &wanted),
        refused
    );

    // Open: the secret of the place goes, that of the hop that stayed does
    // not, and the profile may be saved.
    let open = Arc::new(Source::with(&[
        SecretSlot::Login,
        SecretSlot::Jump,
        SecretSlot::Hop(2),
    ]));
    assert_eq!(
        clear_for_changed_hops(&one(open.clone()), Some(&before), &wanted),
        Ok(())
    );
    // In the order of their names.
    assert_eq!(open.slots(), [SecretSlot::Hop(2), SecretSlot::Login]);

    // Every source counts: one of two that keeps it is enough to refuse.
    let mut both = one(Arc::new(Source::default()));
    both.extend(one(Arc::new(Source {
        locked: true,
        ..Source::with(&[SecretSlot::Jump])
    })));
    assert_eq!(
        clear_for_changed_hops(&both, Some(&before), &wanted),
        refused
    );
}

/// What was open in `docs/BLOCKED.md` (chains, item 8): whoever changes the
/// host of a hop kept its stored secret, which then went to the new host.
///
/// Fails where a changed host, user or port at a place keeps the secret of
/// that place.
#[test]
fn a_hop_whose_host_changes_does_not_keep_the_secret_of_the_old_one() {
    let before = with(vec![hop("one.example", 1), hop("two.example", 2)]);
    let wanted = with(vec![hop("one.example", 1), hop("moved.example", 2)]);
    let source = Arc::new(Source::with(&[SecretSlot::Jump, SecretSlot::Hop(2)]));
    assert_eq!(
        clear_for_changed_hops(&one(source.clone()), Some(&before), &wanted),
        Ok(())
    );
    assert_eq!(source.slots(), [SecretSlot::Jump]);

    // Nothing changes at a place: nothing is touched, also where the
    // source is locked or silent.
    let moved = with(vec![hop("two.example", 2), hop("one.example", 1)]);
    for (locked, silent) in [(true, false), (false, true)] {
        let source = Arc::new(Source {
            locked,
            silent,
            ..Source::with(&[SecretSlot::Jump, SecretSlot::Hop(2)])
        });
        assert_eq!(
            clear_for_changed_hops(&one(source), Some(&before), &moved),
            Ok(())
        );
    }
    // A profile without an id is new: it has no secrets to ask about.
    let mut new = wanted.clone();
    new.id = String::new();
    let silent = Arc::new(Source {
        silent: true,
        ..Source::default()
    });
    assert_eq!(clear_for_changed_hops(&one(silent), None, &new), Ok(()));
}

/// Decision of the owner of 24 December 2026 ("Vergessen"): whoever changes
/// the host or the user of the target kept its stored password, which then
/// went to the new host.
///
/// Fails where the secret of the login stays although the host, the user or
/// the port of the profile is another one, where it goes although nothing
/// of them changed, or where the profile is let through while a source
/// still keeps it.
#[test]
fn another_host_or_user_of_the_target_forgets_the_secret_of_the_login() {
    let before = with(vec![hop("one.example", 1)]);
    let all = [SecretSlot::Login, SecretSlot::Jump];
    let changed = |change: fn(&mut SshProfile)| {
        let mut wanted = before.clone();
        change(&mut wanted);
        wanted
    };
    assert!(!target_is_new(Some(&before), &before));
    assert!(target_is_new(None, &before));
    for wanted in [
        changed(|profile| profile.host = "other.example".to_owned()),
        changed(|profile| profile.port = 2222),
    ] {
        assert!(target_is_new(Some(&before), &wanted));
        let source = Arc::new(Source::with(&all));
        assert_eq!(
            clear_for_changed_hops(&one(source.clone()), Some(&before), &wanted),
            Ok(())
        );
        // The jump host is the login it was.
        assert_eq!(source.slots(), [SecretSlot::Jump]);
        // Locked: not saved, and nothing is gone.
        let locked = Arc::new(Source {
            locked: true,
            ..Source::with(&all)
        });
        assert_eq!(
            clear_for_changed_hops(&one(locked.clone()), Some(&before), &wanted),
            Err(Left::Target)
        );
        assert_eq!(locked.slots(), [SecretSlot::Jump, SecretSlot::Login]);
    }
    // Another user of the target is another login there, and at every jump
    // host that is reached as that user.
    let other_user = changed(|profile| profile.user = "ops".to_owned());
    let source = Arc::new(Source::with(&all));
    assert_eq!(
        clear_for_changed_hops(&one(source.clone()), Some(&before), &other_user),
        Ok(())
    );
    assert!(source.slots().is_empty());

    // What does not say where the login goes changes nothing: the name,
    // and a secret nobody keeps is nothing to ask a silent source about...
    let renamed = changed(|profile| profile.name = "Another name".to_owned());
    let locked = Arc::new(Source {
        locked: true,
        silent: true,
        ..Source::with(&all)
    });
    assert_eq!(
        clear_for_changed_hops(&one(locked), Some(&before), &renamed),
        Ok(())
    );
    // ...but for a changed host it has to be asked: not known is not saved.
    let silent = Arc::new(Source {
        silent: true,
        ..Source::default()
    });
    let moved = changed(|profile| profile.host = "other.example".to_owned());
    assert_eq!(
        clear_for_changed_hops(&one(silent), Some(&before), &moved),
        Err(Left::Target)
    );
}
