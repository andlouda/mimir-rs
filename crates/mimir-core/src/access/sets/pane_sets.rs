//! The sets of a pane, as they are kept and ended.

use super::super::at_click::Seen;
use super::super::limits::narrow_sets;
use super::super::why_void::VoidReason;
use super::*;

/// What a yes to a choice of sets goes by.
#[derive(Clone, Copy)]
struct Given<'a> {
    /// What the user had taken away when they clicked.
    seen: Seen,
    /// Whether what the choice was made from is still so: asked in the turn of
    /// all windows, before anything is written.
    still: &'a dyn Fn() -> bool,
}

impl Gate {
    /// The sets that are on in each pane right now: only panes a client
    /// reaches, only sets that count. A pane without one is left out.
    pub fn pane_sets(&self) -> BTreeMap<u64, PaneSets> {
        self.pane_sets_among(&self.counting_sets())
    }

    pub(super) fn pane_sets_among(&self, counting: &[ApprovalSet]) -> BTreeMap<u64, PaneSets> {
        let hidden = self.hidden_panes();
        let mut sets = self.pane_sets_as_written();
        let state = self.state();
        sets.retain(|pane, sets| {
            sets.on.retain(|id| {
                counting.iter().any(|set| set.id == *id) && !state.takes_pane_set(*pane, id)
            });
            !sets.on.is_empty() && !hidden.contains(pane) && !state.closed.contains(pane)
        });
        sets
    }

    /// The sets the user or the profile of the host chose for each pane,
    /// whether such a set exists and counts or not. A pane where nothing can
    /// be on is left out.
    pub(super) fn pane_sets_as_written(&self) -> BTreeMap<u64, PaneSets> {
        let (own, places, sessions, profiles, store) = {
            let state = self.state();
            (
                state.own_sets.clone(),
                state.places.clone(),
                state.sessions.clone(),
                state.pane_profiles.clone(),
                state.hosts.as_ref().map(|(store, _)| store.clone()),
            )
        };
        let reading = self.seals().reading();
        // One look at the registers for both.
        let registers = self.seals().registers();
        if matches!(reading, Reading::Withheld(_)) || registers.unreadable() {
            return BTreeMap::new();
        }
        let choices = store.as_ref().map(|store| Choices::read(store, &reading));
        let panes: BTreeSet<u64> = own
            .keys()
            .chain(places.keys())
            .chain(profiles.keys())
            .copied()
            .collect();
        let mut found = BTreeMap::new();
        for pane in panes {
            if let Some(sets) = own.get(&pane) {
                found.insert(
                    pane,
                    PaneSets {
                        on: sets.clone(),
                        by_profile: false,
                    },
                );
                continue;
            }
            let choice = match (&choices, places.get(&pane)) {
                (Some(choices), Some(place)) => choices.of(place, sessions.get(&pane)),
                _ => Choice::None,
            };
            // The user's word for the session bounds both.
            let bounded = |mut on: BTreeSet<String>| {
                if let Some(place) = places.get(&pane) {
                    for kept in registers.all() {
                        narrow_sets(kept, place, &mut on);
                    }
                }
                on
            };
            match choice {
                Choice::These(on) => {
                    let (on, by_profile) = (bounded(on), false);
                    found.insert(pane, PaneSets { on, by_profile });
                }
                Choice::Broken => {}
                Choice::None => {
                    let on = store
                        .as_ref()
                        .zip(profiles.get(&pane))
                        .map(|(store, profile)| profile_sets(store, &reading, profile))
                        .unwrap_or_default();
                    let (on, by_profile) = (bounded(on), true);
                    found.insert(pane, PaneSets { on, by_profile });
                }
            }
        }
        found
    }

    /// The set and the rule that let this simple command run unasked in this
    /// pane, as the log names them. Asked last, and only for a command a
    /// rule may cover.
    pub(in crate::access) fn set_that_covers(&self, pane: u64, words: &[String]) -> Option<String> {
        let counting = self.counting_sets();
        let on = self.pane_sets_among(&counting).remove(&pane)?.on;
        counting
            .iter()
            .filter(|set| on.contains(&set.id))
            .find_map(|set| {
                let rule = set.rule_for(words)?;
                Some(sets::allowed_by(&set.id, &rule.id))
            })
    }

    /// The user's own sets that are on in this pane, for the question before
    /// a command: a rule can go into one of them. None while no right can be
    /// kept.
    pub(in crate::access) fn sets_to_offer(&self, pane: u64) -> Vec<SetOffered> {
        if self.rights_wait_for_vault() {
            return Vec::new();
        }
        let counting = self.counting_sets();
        let on = self
            .pane_sets_among(&counting)
            .remove(&pane)
            .map(|sets| sets.on)
            .unwrap_or_default();
        counting
            .into_iter()
            .filter(|set| !set.is_built_in() && on.contains(&set.id))
            .map(|set| SetOffered {
                id: set.id,
                name: set.set.name,
            })
            .collect()
    }

    /// Switches a set on or off in a pane, as the user did on the page "AI".
    /// Returns whether it is on there afterwards. The choice that is written
    /// holds what was on before, with this change.
    ///
    /// Switched on only in a pane a client reaches, for a set that counts,
    /// and only if the log takes the entry for it; while the vault cannot be
    /// opened for seals nothing is on anywhere and nothing goes on. Switched
    /// off at the click, whatever the vault says ([`Gate::begin`]).
    pub fn set_pane_set(&self, pane: u64, set: &str, on: bool) -> bool {
        let set = set.to_owned();
        self.finish(self.begin(UserChange::PaneSet { pane, set, on }))
    }

    /// Switches a set on in a pane, for a change that was begun when `seen`
    /// takings had been ([`Gate::gives`]).
    ///
    /// The choice that is sealed holds what was on before, also by the profile
    /// of the host. That is read here and looked at again in the turn: another
    /// window may have taken a set out of either meanwhile (finding A1 of the
    /// review of `w-gv4`).
    pub(in crate::access) fn switch_pane_set_on(&self, pane: u64, set: &str, seen: Seen) -> bool {
        let _turn = self.switching();
        if self.yes_waits_for_vault() {
            return false;
        }
        let counting = self.counting_sets();
        let on_now = || {
            let sets = self.pane_sets_as_written().remove(&pane);
            sets.map(|sets| sets.on).unwrap_or_default()
        };
        let before = on_now();
        let mut chosen = before.clone();
        // What does not count is not carried on into a sealed choice.
        chosen.retain(|id| counting.iter().any(|known| known.id == *id));
        let was = chosen.contains(set);
        if !counting.iter().any(|known| known.id == set) {
            return self.no_yes(VoidReason::Changed);
        }
        if self.hidden_panes().contains(&pane) || self.state().closed.contains(&pane) {
            return self.no_yes(VoidReason::PaneNotOpen);
        }
        if !was && chosen.len() >= MAX_PANE_SETS {
            return self.no_yes(VoidReason::SetsFull);
        }
        if !was && !self.note_set(SET_ON, Some(pane), set) {
            return false;
        }
        chosen.insert(set.to_owned());
        let still = || on_now() == before || self.no_yes(VoidReason::Changed);
        let given = Given {
            seen,
            still: &still,
        };
        let kept = self.keep_pane_sets(pane, &chosen, true, Some(given));
        if !was && !kept {
            self.or_missing(self.note_set(SET_OFF, Some(pane), set));
        }
        // It was written, and another window may have taken it away since: that
        // one has said so in the log.
        kept && (on_now().contains(set) || self.no_yes(VoidReason::Changed))
    }

    /// Writes the choice for a pane, sealed at once where there is a vault;
    /// for this run only where its session is not known, and where it takes
    /// something away and cannot be written. Called with the turn at the
    /// switches. `given`: it gives something ([`Gate::gives`]).
    fn keep_pane_sets(
        &self,
        pane: u64,
        chosen: &BTreeSet<String>,
        grants: bool,
        given: Option<Given<'_>>,
    ) -> bool {
        let (session, store) = {
            let state = self.state();
            (
                state.sessions.get(&pane).cloned(),
                state.hosts.as_ref().map(|(store, _)| store.clone()),
            )
        };
        let written = match (session, store) {
            (Some(session), Some(store)) => {
                if self.write_pane_sets(&store, &session, chosen, given) {
                    self.state().own_sets.remove(&pane);
                    return true;
                }
                false
            }
            // For this run: no more than one that is kept, if the user
            // took anything away since.
            _ => match given {
                Some(given) => {
                    let remember = |_: Yes<'_>| {
                        let may = (given.still)();
                        if may {
                            self.state().own_sets.insert(pane, chosen.clone());
                        }
                        may
                    };
                    return self.gives(given.seen, remember) == Some(true);
                }
                None => true,
            },
        };
        if written || !grants {
            self.state().own_sets.insert(pane, chosen.clone());
        }
        written
    }

    /// Writes the choice for a session in the place of any it had. Called
    /// with the turn at the switches, never with the one at the disk.
    ///
    /// Writing it, sealing it and ending the one before are one step against
    /// a click: one that fell in between met two choices for the session, did
    /// nothing, and the set it switched off was on again after the next start
    /// (finding H3 of the second review of 25 December 2026).
    ///
    /// Only those are ended that were read in the turn before the write. One
    /// that is there since is the choice of a "no" that went without the turn:
    /// with it gone the profile would switch on again what it had just switched
    /// off (finding B1 of the review of `w-gv4`).
    ///
    /// `true` if it was written and stands, or if a "no" since put its own word
    /// in its place.
    fn write_pane_sets(
        &self,
        store: &Store,
        session: &PaneSession,
        chosen: &BTreeSet<String>,
        given: Option<Given<'_>>,
    ) -> bool {
        let Some(id) = self.stored(Store::new_id()) else {
            return false;
        };
        let value = PaneSetsValue::of(session, chosen);
        if !value.is_sound() {
            return self.no_yes(VoidReason::Changed);
        }
        let of_this_session =
            |known: &PaneSetsValue| known.names(session.profile.as_deref(), &session.session);
        let read_the_others = || self.choice_ids(store, of_this_session);
        // The one before goes only once another one counts in its place: with it
        // gone the profile would decide again.
        let end_the_others = |others: &BTreeSet<String>| {
            self.end_pane_sets(store, |known, value| {
                others.contains(known) && of_this_session(value)
            });
        };
        let Some(given) = given else {
            let _kept = self.kept_turn();
            return self.all_windows(|_| {
                let others = read_the_others();
                self.restrict_sets(session, chosen);
                let stored = store.put(PANE_SETS_KIND, &id, &value).is_ok();
                // Where the entry cannot be written the seal is made without it:
                // then nothing is on in that session after the next start either
                // ([`Choices::of`]), instead of the older choice (rest of finding
                // H1.3). What takes stays beside the older one, and while two are
                // there neither counts.
                let sealed = self.seal_no(PANE_SETS_KIND, &id, &value);
                if stored && sealed {
                    end_the_others(&others);
                }
                stored && sealed
            });
        };
        // Not if the user took something away since it was begun: then
        // the choice that stands stays as it is.
        let put = |yes: Yes<'_>| {
            if !(given.still)() {
                return false;
            }
            let bound = self.sets_bound(session);
            let others = read_the_others();
            // The register comes last: it holds down an older choice whose seal
            // still stands, also if the run breaks off before.
            if !self.put_yes(yes, store, PANE_SETS_KIND, &id, &value) {
                return false;
            }
            if self.lift_sets(session, chosen, yes) {
                end_the_others(&others);
                return true;
            }
            // What was to give leaves nothing behind, nor in the register if it
            // took a part of the words.
            if let Some(bound) = &bound {
                self.restrict_sets(session, bound);
            }
            // But for what a "no" made of it since: that is its word, and
            // without it the profile would decide again.
            let there = crate::access::live_value(store, PANE_SETS_KIND, &id);
            if there != serde_json::to_value(&value).ok() {
                return true;
            }
            self.seals().dropped(PANE_SETS_KIND, &id);
            let _ = store.delete(PANE_SETS_KIND, &id);
            false
        };
        self.gives(given.seen, put) == Some(true)
    }

    /// The ids of the choices `which` names by what their entry or their seal
    /// says, for [`Gate::end_pane_sets`] later on.
    pub(in crate::access) fn choice_ids(
        &self,
        store: &Store,
        which: impl Fn(&PaneSetsValue) -> bool,
    ) -> BTreeSet<String> {
        let stored = Reading::Unsealed.entries(store, PANE_SETS_KIND);
        let mut ids: BTreeSet<String> = stored
            .unwrap_or_default()
            .iter()
            .filter(|read| read.shown_as().is_some_and(|value| which(&value)))
            .map(|read| read.id().to_owned())
            .collect();
        if let Reading::Open(opened) = self.seals().reading() {
            for (id, value) in opened.kept(PANE_SETS_KIND) {
                if serde_json::from_value(value).is_ok_and(|value| which(&value)) {
                    ids.insert(id);
                }
            }
        }
        ids
    }

    /// A yes to a set in a pane broke off between its choice and the end of the
    /// one before ([`Gate::write_pane_sets`]): two that count stand for one
    /// session, and while they do nothing is on there. The one that switches on
    /// more goes, so it is as it was before that yes. Where neither is a part of
    /// the other nobody can tell, and both stay. Of two that say the same one
    /// goes. These are the ids of those that go, for [`Gate::settle_drafts`].
    pub(in crate::access) fn second_choices(&self, store: &Store) -> BTreeSet<String> {
        let reading = self.seals().reading();
        let counting: Vec<(String, PaneSetsValue)> = reading
            .entries(store, PANE_SETS_KIND)
            .unwrap_or_default()
            .iter()
            .filter_map(|read| Some((read.id().to_owned(), read.counted_as::<PaneSetsValue>()?)))
            .collect();
        let is_more = |(id, value): &(String, PaneSetsValue)| {
            counting.iter().any(|(other, less)| {
                let goes = less.sets.len() < value.sets.len() || other < id;
                other != id && less.is_no_more_than(value) && goes
            })
        };
        let more = counting.iter().filter(|choice| is_more(choice));
        more.map(|(id, _)| id.clone()).collect()
    }

    /// Ends every kept choice `ends` names by its id and what it holds,
    /// sealed or not. An entry whose seal was made for another session goes,
    /// and its seal stays: it keeps the choice for that one. Called with the
    /// turn at the switches.
    pub(in crate::access) fn end_pane_sets(
        &self,
        store: &Store,
        ends: impl Fn(&str, &PaneSetsValue) -> bool,
    ) {
        let seals = self.seals();
        for read in Reading::Unsealed
            .entries(store, PANE_SETS_KIND)
            .unwrap_or_default()
        {
            if read
                .shown_as::<PaneSetsValue>()
                .is_some_and(|value| ends(read.id(), &value))
            {
                // The entry first: a seal without one keeps everything off.
                let _ = store.delete(PANE_SETS_KIND, read.id());
                seals.dropped_as(PANE_SETS_KIND, read.id(), read.shown_only());
            }
        }
        let mut gone: BTreeSet<String> = BTreeSet::new();
        if let Reading::Open(opened) = seals.reading() {
            gone.extend(
                opened
                    .kept(PANE_SETS_KIND)
                    .into_iter()
                    .filter(|(id, value)| {
                        serde_json::from_value::<PaneSetsValue>(value.clone())
                            .is_ok_and(|value| ends(id, &value))
                    })
                    .map(|(id, _)| id),
            );
        }
        for id in gone {
            let _ = store.delete(PANE_SETS_KIND, &id);
            seals.dropped(PANE_SETS_KIND, &id);
        }
    }

    /// The pane was isolated: nothing that was allowed for it stays. An
    /// empty choice takes the place of what was on, so that the sets of its
    /// profile do not come back with the end of the isolation either. Called
    /// with the turn at the switches.
    pub(in crate::access) fn drop_sets_of(&self, pane: u64) {
        let on = self
            .pane_sets_as_written()
            .remove(&pane)
            .map(|sets| sets.on)
            .unwrap_or_default();
        if on.is_empty() && !self.may_have_sets_when_open(pane) {
            return;
        }
        let _ = self.keep_pane_sets(pane, &BTreeSet::new(), false, None);
        for set in on {
            self.or_missing(self.note_set(SET_OFF, Some(pane), &set));
        }
    }

    /// The user takes away the choice for a pane whose entry does not carry
    /// its seal: an empty one stands in its place, sealed, so that taking it
    /// away never brings the sets of the profile back. Where the seal was made
    /// for another session, what it keeps goes back into the store instead:
    /// taking the changed entry away must not end the choice for that one. The
    /// session the entry names gets the empty choice then in an entry of its
    /// own, unless it has one. That switches on again what the seal names, so
    /// it is done only to the entry the page showed (finding M3.1 of the review
    /// of the fixes of 25 December 2026), and the page says it
    /// ([`Unconfirmed::is_of_other_session`]).
    pub(in crate::access) fn discard_pane_sets(
        &self,
        store: &Store,
        shown: &Unconfirmed,
        clicked: Clicked,
    ) -> bool {
        let _turn = self.switching();
        let id = shown.id.as_str();
        let Some(said) = crate::access::live_value(store, PANE_SETS_KIND, id) else {
            return false;
        };
        let Ok(value) = serde_json::from_value::<PaneSetsValue>(said.clone()) else {
            return false;
        };
        let none = PaneSetsValue {
            sets: BTreeSet::new(),
            ..value
        };
        if let Some(kept) = self.choice_of_other_session(id, &said) {
            let put_back = |yes: Yes<'_>| {
                shown.is_still_said(store)
                    && self.keep_off(store, id, &none)
                    && self.place_yes(yes, store, PANE_SETS_KIND, id, &kept)
            };
            return self.gives(clicked.seen, put_back) == Some(true);
        }
        self.restrict_sets_of(&none);
        store.put(PANE_SETS_KIND, id, &none).is_ok() && self.seal_no(PANE_SETS_KIND, id, &none)
    }

    /// Writes and seals this empty choice in an entry of its own, unless one
    /// beside the entry `id` names the session already: two would stand in
    /// each other's way.
    fn keep_off(&self, store: &Store, id: &str, none: &PaneSetsValue) -> bool {
        let has_one = Reading::Unsealed
            .entries(store, PANE_SETS_KIND)
            .unwrap_or_default()
            .iter()
            .filter(|read| read.id() != id)
            .filter_map(Verified::shown_as::<PaneSetsValue>)
            .any(|value| value.names(none.profile.as_deref(), &none.session));
        has_one
            || Store::new_id().is_ok_and(|other| {
                store.put(PANE_SETS_KIND, &other, none).is_ok()
                    && self.seal_no(PANE_SETS_KIND, &other, none)
            })
    }

    /// What the seal of this entry keeps, where it was made for another
    /// session than the one `said` names.
    fn choice_of_other_session(
        &self,
        id: &str,
        said: &serde_json::Value,
    ) -> Option<serde_json::Value> {
        let Reading::Open(opened) = self.seals().reading() else {
            return None;
        };
        opened
            .seals_other_session(PANE_SETS_KIND, id, said)
            .then(|| opened.kept_of(PANE_SETS_KIND, id))
            .flatten()
    }

    /// Before a choice the user confirms gets the seal of its entry: where
    /// that seal was made for another session, its choice is kept in an entry
    /// of its own first. `false` if it could not be, and then nothing may be
    /// confirmed. Called with the turn at the disk.
    ///
    /// Compared with `content`, which is what gets the seal, and never with
    /// what the file says by now: one that is gone or changed back meanwhile
    /// would say that there is nothing to keep (finding H1.2 of the review of
    /// the fixes of 25 December 2026). A seal that does not say whose choice it
    /// keeps is not replaced either.
    pub(in crate::access) fn keep_choice_of_other_session(
        &self,
        store: &Store,
        id: &str,
        content: &serde_json::Value,
    ) -> bool {
        if let Reading::Open(opened) = self.seals().reading() {
            if opened.has_seal(PANE_SETS_KIND, id) && opened.kept_of(PANE_SETS_KIND, id).is_none() {
                return false;
            }
        }
        let Some(kept) = self.choice_of_other_session(id, content) else {
            return true;
        };
        Store::new_id().is_ok_and(|other| {
            store.put(PANE_SETS_KIND, &other, &kept).is_ok()
                && self.seal_no(PANE_SETS_KIND, &other, &kept)
        })
    }

    /// While the seals cannot be checked nothing is on, and nothing says what
    /// would be: whether the pane may have sets once the vault is open.
    pub(super) fn may_have_sets_when_open(&self, pane: u64) -> bool {
        if !matches!(self.seals().reading(), Reading::Withheld(_)) {
            return false;
        }
        let (place, profile, store) = {
            let state = self.state();
            (
                state.places.get(&pane).cloned(),
                state.pane_profiles.get(&pane).cloned(),
                state.hosts.as_ref().map(|(store, _)| store.clone()),
            )
        };
        let Some(store) = store else {
            return false;
        };
        let chosen = place.is_some_and(|place| {
            Reading::Unsealed
                .entries(&store, PANE_SETS_KIND)
                .unwrap_or_default()
                .iter()
                .filter_map(Verified::shown_as::<PaneSetsValue>)
                .any(|value| {
                    !value.sets.is_empty() && value.names(place.profile.as_deref(), &place.session)
                })
        });
        chosen
            || profile.is_some_and(|profile| {
                !profile_sets(&store, &Reading::Unsealed, &profile).is_empty()
            })
    }

    /// The session of a pane is known now: a choice for an earlier session of
    /// its name ends, and one the user made before is kept from now on.
    /// Called with the turn at the switches.
    ///
    /// `seen`: how many takings had been when this was begun. The early
    /// choice gives, so it is not written if the user took something away
    /// since, nor with a set the user has just switched off
    /// ([`Gate::gives`]).
    pub(in crate::access) fn settle_pane_sets(
        &self,
        pane: u64,
        session: &PaneSession,
        store: &Store,
        isolated: bool,
        seen: Seen,
    ) {
        self.end_pane_sets(store, |_, value| {
            value.names(session.profile.as_deref(), &session.session) && !value.is_for(session)
        });
        // The pane is isolated: nothing that was allowed for it stays, as
        // with the switch of simple commands, also where it was isolated
        // before its session was known. An empty choice, so that the sets of
        // its profile do not come back with the end of the isolation
        // (finding L2 of the review of 24 December 2026 of what had landed).
        if isolated {
            self.state().own_sets.remove(&pane);
            let mut empty = false;
            let mut chosen = false;
            for read in Reading::Unsealed
                .entries(store, PANE_SETS_KIND)
                .unwrap_or_default()
            {
                if let Some(value) = read.shown_as::<PaneSetsValue>() {
                    if value.is_for(session) {
                        empty |= value.sets.is_empty();
                        chosen |= !value.sets.is_empty();
                    }
                }
            }
            // On this machine nothing is on without a choice.
            if chosen || (!empty && session.profile.is_some()) {
                let _ = self.write_pane_sets(store, session, &BTreeSet::new(), None);
            }
            return;
        }
        let early = {
            let state = self.state();
            state.own_sets.get(&pane).map(|chosen| {
                chosen
                    .iter()
                    .filter(|set| !state.takes_pane_set(pane, set))
                    .cloned()
                    .collect::<BTreeSet<String>>()
            })
        };
        if let Some(chosen) = early {
            // Made from what this run remembers: no other window changes that.
            let given = Given {
                seen,
                still: &|| true,
            };
            if !self.rights_wait_for_vault()
                && self.write_pane_sets(store, session, &chosen, Some(given))
            {
                self.state().own_sets.remove(&pane);
            }
        }
    }
}
