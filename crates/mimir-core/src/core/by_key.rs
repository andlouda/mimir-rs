//! What a hardware key that is a way into the vault may set (`docs/SPEC.md`,
//! "Jeder Zugang berechtigt"; decision of the owner of 29 December 2026): a
//! further hardware key, and a master password. The vault has to be open,
//! and the key answers with its PIN and a touch, through the one guard.
//!
//! The further key is added by [`super::add_key`]; here is the step before
//! it, the proof that makes room for the new key at the port. And here is
//! the act that keeps only the ways that are there ("Nur behalten, was da
//! ist").

use super::*;
use crate::secrets::By;

/// The first step of adding a key that is proved by another: checks this
/// proof by key as every proof, and leaves a note that lasts long enough to
/// swap the two (`crate::key_grant`). Nothing about the vault changes.
pub(super) fn prove_for_a_key(
    memory: &MemoryGuard,
    vault: Option<&Vault>,
    key: Option<&Mutex<KeyGuard>>,
    grant: &KeyGrant,
    proof: &VaultProof,
) -> Result<Response, Response> {
    memory.lets_open()?;
    // Known without a proof, and a locked vault takes no key: nobody touches
    // one to hear that.
    vault_open(vault_there(vault)?)?;
    // Read before the proof. If the vault is opened anew before the proof
    // is made, the grant names an opening that is over.
    let opening = vault.and_then(Vault::opening);
    let vault = proved_open(memory, vault, key, proof)?;
    // Said before anybody swaps the keys.
    vault.room_for_a_way().map_err(vault_refusal)?;
    let opening = opening.ok_or_else(|| vault_refusal(SecretError::Locked))?;
    grant.give(opening, std::time::Instant::now());
    Ok(Response::VaultProofKept {
        seconds: u32::try_from(crate::key_grant::LASTS.as_secs()).unwrap_or(u32::MAX),
    })
}

/// The master password that is to be set, and the key that proves it.
pub(super) struct MasterAsked<'a> {
    pub(super) way: &'a str,
    pub(super) pin: &'a SecretText,
    pub(super) confirmed: bool,
    pub(super) new: &'a SecretText,
}

/// Whether the vault has a master password, as its head says.
pub(super) fn has_a_master(vault: &Vault) -> bool {
    vault.ways().is_ok_and(|ways| {
        ways.iter()
            .any(|way| way.kind == WayKind::MasterPassword)
    })
}

/// What the hardware key of this way answers to the question of the way, for
/// the vault to judge in the turn of a change. The vault is open, and by the
/// same opening once the key has answered.
fn answer_of(
    vault: &Vault,
    key: Option<&Mutex<KeyGuard>>,
    way: &str,
    pin: &SecretText,
    confirmed: bool,
) -> Result<Secret, Response> {
    // A way that is not there, or is no hardware key, costs no touch.
    let question = match vault.key_question(way) {
        Ok(question) => question,
        Err(SecretError::NoSuchWay) => return Err(no_way_in()),
        Err(failure) => return Err(vault_refusal(failure)),
    };
    let mut turn = at_key(key)?;
    let opening = vault.opening();
    let said = turn.answer(
        &secret(pin),
        confirmed,
        &question.relying_party,
        &question.credential,
        &question.salt,
    );
    let answer = way_said(&turn, said)?;
    drop(turn);
    // The key took its time: a vault that was locked meanwhile, and maybe
    // opened again, is not changed on that touch.
    still_open(vault, opening)?;
    Ok(answer)
}

/// Removes these ways in one step, with a new master password if there is
/// one (`Vault::keep_only_ways`). The proof is judged by the vault in the
/// same turn as the change.
pub(super) fn keep_only_ways(
    memory: &MemoryGuard,
    vault: Option<&Vault>,
    key: Option<&Mutex<KeyGuard>>,
    proof: &VaultProof,
    drop: &[String],
    new: Option<&SecretText>,
) -> Result<Response, Response> {
    memory.lets_open()?;
    let vault = vault_there(vault)?;
    vault_open(vault)?;
    let typed = proof_master(proof);
    let answer;
    let by = match proof {
        VaultProof::Before {} => return Err(proof_over()),
        VaultProof::Master { .. } => match &typed {
            Some(master) => By::Master(master),
            None => return Err(no_way_in()),
        },
        VaultProof::Key {
            way,
            pin,
            confirmed,
        } => {
            answer = answer_of(vault, key, way, pin, *confirmed)?;
            By::Key {
                way,
                answer: &answer,
            }
        }
    };
    let new = new.map(secret);
    let answers = vault.take_answers();
    let kept = vault.keep_only_ways(drop, by, new.as_ref(), &answers);
    if kept.is_err() {
        vault.give_back_answers(answers);
    }
    match kept {
        Ok(()) => Ok(vault_ways(vault)),
        // The key answered, and it is not the key of this way.
        Err(SecretError::Wrong) if is_key_proof(proof) => Err(no_way_in()),
        Err(failure) => Err(vault_refusal(failure)),
    }
}

/// Sets a master password with a hardware key as the proof: a new one where
/// the vault has one (then it gets a new key, and every hardware key has
/// answered for it before), or the one it had none of. What the key
/// answered is judged by the vault in the same step as the change.
pub(super) fn set_master_by_key(
    memory: &MemoryGuard,
    vault: Option<&Vault>,
    key: Option<&Mutex<KeyGuard>>,
    asked: &MasterAsked<'_>,
) -> Result<Response, Response> {
    memory.lets_open()?;
    let vault = vault_there(vault)?;
    vault_open(vault)?;
    let answer = answer_of(vault, key, asked.way, asked.pin, asked.confirmed)?;
    // What the keys answered for a new key of the vault: only taken where
    // there will be one, and given back where there was none after all.
    let answers = if has_a_master(vault) {
        vault.take_answers()
    } else {
        Vec::new()
    };
    let set = vault.set_master_by_key(asked.way, &answer, &secret(asked.new), &answers);
    if set.is_err() {
        vault.give_back_answers(answers);
    }
    match set {
        Ok(()) => Ok(Response::Done),
        // The key answered, and it is not the key of this way.
        Err(SecretError::Wrong | SecretError::NoSuchWay) => Err(no_way_in()),
        Err(failure) => Err(vault_refusal(failure)),
    }
}
