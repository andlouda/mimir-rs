//! Which secrets of a profile there are, now that it may have several jump
//! hosts (`docs/SPEC.md`, "Ketten von Jump Hosts", "Geheimnisse je Sprung").
//!
//! A secret belongs to a hop by the place the hop carries with it
//! ([`mimir_proto::ssh::SshJump::slot`]), never by where the hop stands in
//! the chain: a hop that is moved takes its secret along. A place whose hop
//! has gone from the saved profile is emptied at that save, so that a hop
//! that comes later never finds the secret of another one there.
//!
//! Emptying can fail (a vault that is locked deletes nothing), so it is not
//! what keeps a secret from another host. What does is asked before a
//! profile is saved ([`clear_for_changed_hops`]): a hop that is new at its
//! place, or reaches another host, user or port there than the hop the
//! profile had at that place, is saved only once the place is known to hold
//! no secret. Where that cannot be made sure, the profile is not saved
//! (review of the patch for chains, S12).

use mimir_proto::ssh::{HopAt, SshProfile};
use mimir_proto::SecretSlot;

use crate::askpass::{profile_secret, secret_id};
use crate::secrets::{SecretId, SecretSource};

/// The places of the secrets of this profile among the names a source keeps.
pub(crate) fn kept_of(kept: &[SecretId], profile: &str) -> Vec<SecretSlot> {
    kept.iter()
        .filter_map(profile_secret)
        .filter(|(whose, _)| whose == profile)
        .map(|(_, slot)| slot)
        .collect()
}

/// The places of jump hosts this profile has no hop for.
fn without_hop(profile: &SshProfile) -> impl Iterator<Item = SecretSlot> + '_ {
    SecretSlot::all().filter(|slot| {
        slot.jump()
            .is_some_and(|slot| profile.jumps.iter().all(|jump| jump.slot != slot))
    })
}

/// Deletes the secrets of a source that belong to no hop of the profile as
/// it was just saved. What cannot be deleted stays and is still named by the
/// page "Vault".
pub(crate) fn forget_gone_hops(source: &dyn SecretSource, saved: &SshProfile) {
    let Ok(kept) = source.kept() else {
        return;
    };
    let kept = kept_of(&kept, &saved.id);
    for slot in without_hop(saved).filter(|slot| kept.contains(slot)) {
        if let Some(name) = secret_id(&saved.id, slot) {
            let _ = source.delete(&name);
        }
    }
}

/// The hops of `wanted` that are new at their place for a secret: the
/// profile had no hop at that place before, or one that was reached as
/// another user, at another host or at another port. Each with its place in
/// the chain, counted from 0. A hop that only moved in the chain is not
/// among them: its secret is its own.
fn new_at_their_place(before: Option<&SshProfile>, wanted: &SshProfile) -> Vec<(usize, u8)> {
    wanted
        .jumps
        .iter()
        .enumerate()
        .filter(|(_, jump)| {
            let was = before.and_then(|before| {
                let there = before.jumps.iter().find(|was| was.slot == jump.slot)?;
                Some(there.way_hop(&before.user))
            });
            was != Some(jump.way_hop(&wanted.user))
        })
        .map(|(index, jump)| (index, jump.slot))
        .collect()
}

/// Whether the host of the profile itself is another login than it was:
/// another host, user or port, or a profile nobody could read before. The
/// stored password or passphrase of the login was the old one's (decision
/// of the owner of 24 December 2026: "Vergessen", for the target as for a
/// jump host).
fn target_is_new(before: Option<&SshProfile>, wanted: &SshProfile) -> bool {
    before.map(SshProfile::way_end) != Some(wanted.way_end())
}

/// Whose stored secret is left where a profile is not saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Left {
    /// That of the login at the host of the profile.
    Target,
    /// That of the jump host that stood at the place of this one.
    Hop(HopAt),
}

/// Makes sure that nothing the profile that is about to be saved logs in to
/// finds a secret that was kept for another login: for the host of the
/// profile where it is another one ([`target_is_new`]) and for every hop
/// that is new at its place ([`new_at_their_place`]), the secret of that
/// place is deleted in every one of these sources, and each source is asked
/// afterwards whether it is gone.
///
/// `Err` names the first for which that is not known: a source that could
/// not be reached, could not say what it keeps, or still keeps the secret
/// (a locked vault deletes nothing). Then the profile must not be saved:
/// not saved is the one state in which that secret can never be given.
/// Nothing is touched for a profile where nothing changed, or without an id
/// (a new profile has no secrets).
pub(crate) fn clear_for_changed_hops<Failure>(
    sources: &[Result<std::sync::Arc<dyn SecretSource>, Failure>],
    before: Option<&SshProfile>,
    wanted: &SshProfile,
) -> Result<(), Left> {
    let emptied = |place: SecretSlot| {
        let Some(name) = secret_id(&wanted.id, place) else {
            return true;
        };
        sources.iter().all(|source| {
            let Ok(source) = source else {
                return false;
            };
            let _ = source.delete(&name);
            source
                .kept()
                .is_ok_and(|kept| !kept_of(&kept, &wanted.id).contains(&place))
        })
    };
    if target_is_new(before, wanted) && !emptied(SecretSlot::Login) {
        return Err(Left::Target);
    }
    for (index, slot) in new_at_their_place(before, wanted) {
        if !emptied(SecretSlot::of_jump(slot)) {
            return Err(Left::Hop(HopAt {
                number: u8::try_from(index + 1).unwrap_or(u8::MAX),
                host: wanted.jumps[index].host.clone(),
            }));
        }
    }
    Ok(())
}

/// Deletes every secret of a profile that is gone.
pub(crate) fn forget_all(source: &dyn SecretSource, profile: &str) {
    let kept = source.kept().ok().map(|kept| kept_of(&kept, profile));
    for slot in SecretSlot::all() {
        // The two every profile could always have are deleted whatever the
        // source lists; the others where it lists them or cannot be asked.
        let always = matches!(slot, SecretSlot::Login | SecretSlot::Jump);
        let listed = kept.as_ref().is_none_or(|kept| kept.contains(&slot));
        if let Some(name) = secret_id(profile, slot).filter(|_| always || listed) {
            let _ = source.delete(&name);
        }
    }
}

#[cfg(test)]
#[path = "hop_secrets_changed_tests.rs"]
mod changed_tests;

#[cfg(test)]
mod tests {
    use mimir_proto::ssh::{SshJump, MAX_JUMP_SLOT};

    use super::*;

    const PROFILE: &str = "0123456789abcdef0123456789abcdef";

    /// Fails if a place of a hop had no name of its own, or if a name that
    /// is not the one form were read (`askpass::secret_id`,
    /// `askpass::profile_secret`).
    #[test]
    fn every_place_has_one_name_and_only_that_name_is_read() {
        let mut names = Vec::new();
        for slot in SecretSlot::all() {
            let id = secret_id(PROFILE, slot).expect("a name");
            assert_eq!(profile_secret(&id), Some((PROFILE.to_owned(), slot)));
            assert!(!names.contains(&id), "{}", id.as_str());
            names.push(id);
        }
        assert_eq!(names.len(), 1 + usize::from(MAX_JUMP_SLOT));
        assert_eq!(names[1].as_str(), format!("ssh/{PROFILE}/jump"));
        assert_eq!(names[2].as_str(), format!("ssh/{PROFILE}/jump2"));
        for slot in [0, 1, MAX_JUMP_SLOT + 1] {
            assert_eq!(secret_id(PROFILE, SecretSlot::Hop(slot)), None, "{slot}");
        }
        for other in ["jump1", "jump02", "jump17", "jump-2", "jump2x", "hop2"] {
            if let Some(id) = SecretId::new(&format!("ssh/{PROFILE}/{other}")) {
                assert_eq!(profile_secret(&id), None, "{other}");
            }
        }
    }

    /// Fails if the places were counted by where a hop stands
    /// (`without_hop`): after moving the hops nothing may be emptied, after
    /// removing one only its own.
    #[test]
    fn only_the_place_of_a_hop_that_is_gone_is_emptied() {
        let hop = |host: &str, slot| SshJump {
            host: host.to_owned(),
            slot,
            ..SshJump::default()
        };
        let with = |jumps| SshProfile {
            id: PROFILE.to_owned(),
            jumps,
            ..SshProfile::default()
        };
        let moved = with(vec![hop("b", 2), hop("a", 1)]);
        assert!(without_hop(&moved).all(|slot| !matches!(slot, SecretSlot::Jump)));
        assert!(without_hop(&moved).all(|slot| slot != SecretSlot::Hop(2)));
        let one_gone = with(vec![hop("b", 2)]);
        assert!(without_hop(&one_gone).any(|slot| slot == SecretSlot::Jump));
        assert!(without_hop(&one_gone).all(|slot| slot != SecretSlot::Hop(2)));
        assert!(without_hop(&one_gone).all(|slot| slot != SecretSlot::Login));
    }
}
