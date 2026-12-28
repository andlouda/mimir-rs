//! Applying a settings preset in the gate (`docs/SPEC.md`,
//! "Einstellungsvorlagen", "Anwenden" and "Nach einem Start";
//! `docs/VORLAGEN-BAUPLAN.md`, V5 and V6): the stricter part with the click,
//! what opens with one yes for the whole list, all of it or nothing, and what
//! ends at the next start. Each case ends in a real restart.

mod takings;

use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use mimir_core::access::{
    AccessSettings, AnswerWay, Approval, AskedAbout, Clicked, CoreSide, DeveloperMode, Gate,
    PresetNarrowed, PresetNext, PresetOpened, PresetShown, Ticket, Widening, DEVELOPER_KIND,
    PRESET_APPLIED, PRESET_ENDED, PRESET_OPENED, PRESET_PARTLY, PRESET_TAKEN_BACK,
    WIDENING_REST_MS,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditSink};
use mimir_core::limits::{MachineItem, Standing};
use mimir_core::presets::apply::Taken;
use mimir_core::presets::plan::{Gives, HookEntry, Narrowing, Opening, Posture};
use mimir_core::presets::{BuiltIn, OwnPreset, PresetId, PRESET_KIND};
use mimir_core::record_level;
use mimir_core::seal::{Seals, BESIDE_KIND, HELD_KIND, INDEX_NAME};
use mimir_core::store::Store;
use mimir_core::vault_lock::save_auto_lock;
use mimir_proto::control::{Level, Levels, Tool};
use mimir_proto::{RecordLevel, VaultAutoLock};
use takings::{words, Setup, Vault, DEVELOPER_ON, EVERY_VAULT, PLANTED};

const FITS: HookEntry = HookEntry::Fits;

/// Keeps every entry and takes no more than `room`.
struct Log {
    entries: Mutex<Vec<AuditEntry>>,
    room: AtomicUsize,
}

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        let mut entries = self.entries.lock().unwrap();
        if entries.len() >= self.room.load(Ordering::SeqCst) {
            return Err(AuditError);
        }
        entries.push(entry.clone());
        Ok(())
    }
}

/// What the core of the sessions does for the window.
struct Core {
    store: Arc<Store>,
    seals: Seals,
}

impl CoreSide for Core {
    fn record_on(&self) -> bool {
        record_level::save(&self.store, &self.seals, RecordLevel::Actions).is_ok()
    }

    fn vault_locks_within(&self, time: VaultAutoLock) -> bool {
        save_auto_lock(&self.store, &self.seals, time).is_ok()
    }
}

/// One run of Mimir over a vault and a directory, as the program begins it:
/// access off, levels 1 and 2 on.
struct Run {
    gate: Gate,
    log: Arc<Log>,
    now: Arc<AtomicU64>,
    core: Core,
    tickets: AtomicU64,
}

/// A run over these seals and this store.
fn run_of(seals: Seals, store: Arc<Store>, directory: &std::path::Path) -> Run {
    let log = Arc::new(Log {
        entries: Mutex::default(),
        room: AtomicUsize::new(usize::MAX),
    });
    let now = Arc::new(AtomicU64::new(1_766_160_000_000));
    let clock = now.clone();
    let gate = Gate::with_clock(Arc::new(takings::Window), log.clone(), move || {
        clock.load(Ordering::SeqCst)
    });
    gate.use_seals(seals.clone());
    gate.use_store(store.clone(), directory.to_owned());
    gate.settle_seals();
    Run {
        gate,
        log,
        now,
        core: Core { store, seals },
        tickets: AtomicU64::new(0),
    }
}

/// The program starts anew over what is on the disk.
fn begin(setup: &mut Setup) -> Run {
    setup.store = Arc::new(Store::open(setup.directory.path()).unwrap());
    setup.seals = Setup::seals_of(setup.vault, &setup.place, &setup.store);
    run_of(
        setup.seals.clone(),
        setup.store.clone(),
        setup.directory.path(),
    )
}

/// A second window over the same vault and directory, with its vault open.
fn second(setup: &Setup) -> Run {
    let place = setup.place.another_window();
    place.unlock();
    let store = Arc::new(Store::open(setup.directory.path()).unwrap());
    run_of(Seals::new(place), store, setup.directory.path())
}

impl Run {
    fn posture(&self) -> Posture {
        self.gate.posture(FITS)
    }

    /// What the page shows of this preset.
    fn shown(&self, preset: BuiltIn) -> PresetShown {
        PresetShown {
            id: PresetId::BuiltIn(preset),
            preset: preset.preset(),
            plan: preset.preset().plan(&self.posture()),
            comes_back: self.gate.standing_list(),
            hook_entry: FITS,
        }
    }

    /// The click on "Apply" and what follows on the thread.
    fn apply(&self, preset: BuiltIn) -> PresetNarrowed {
        let begun = self.gate.begin_preset(self.shown(preset)).expect("usable");
        self.gate.finish_preset(begun, &self.core)
    }

    fn asked(&self, preset: BuiltIn) -> AskedAbout {
        match self.apply(preset).next {
            PresetNext::Ask(about) => about,
            other => panic!("{preset:?}: no question: {other:?}"),
        }
    }

    /// The window asks this list, and the user says yes in time.
    fn yes_to(&self, list: Vec<Widening>) -> PresetOpened {
        let ticket = Ticket(self.tickets.fetch_add(1, Ordering::SeqCst) + 1);
        assert!(self.gate.ask_to_widen_all(ticket, list));
        self.now.fetch_add(WIDENING_REST_MS, Ordering::SeqCst);
        let clicked = self.gate.clicked();
        self.gate.open_preset(ticket, AnswerWay::Click, clicked)
    }

    fn apply_with_yes(&self, preset: BuiltIn) {
        let about = self.asked(preset);
        assert_eq!(
            self.yes_to(about.widenings),
            PresetOpened::All,
            "{preset:?}"
        );
        assert!(self.holds(preset), "{preset:?}: {:?}", self.posture());
    }

    /// Whether what holds is what the preset says.
    fn holds(&self, preset: BuiltIn) -> bool {
        let deviation = preset.preset().plan(&self.posture()).deviation();
        !deviation.is_modified()
    }

    fn said(&self) -> Vec<&'static str> {
        let entries = self.log.entries.lock().unwrap();
        entries.iter().map(|entry| entry.tool).collect()
    }

    /// Whether an AI can do no more than read, by what is in force here.
    fn nothing_is_open(&self) -> bool {
        let now = self.posture();
        let levels = now.levels.unwrap();
        !levels.write && !levels.run && !self.gate.developer().on
    }
}

const ALL: Levels = Levels {
    read: true,
    navigate: true,
    write: true,
    run: true,
};

/// Everything a user can have open: every level, approvals of each kind, and
/// the developer mode for good.
fn open_everything(run: &Run) {
    run.gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: ALL,
    });
    let rule = mimir_core::access::Allows::Command(words("git status"));
    assert!(run.gate.add_rule(&rule));
    assert!(run.gate.set_developer_unticketed(DEVELOPER_ON));
}

/// "Production" from anything, whatever the vault says: one click, nothing
/// waits. Fails if the stricter part needs the vault, or if a part of it is
/// forgotten by a restart.
#[test]
fn production_holds_with_one_click_and_after_a_restart() {
    for vault in EVERY_VAULT {
        for everything in [true, false] {
            let at = format!("{vault:?}, everything open: {everything}");
            let mut setup = Setup::new(vault);
            let run = begin(&mut setup);
            if everything {
                open_everything(&run);
            }
            let _ = run.posture();
            setup.lock_if_locked();
            let narrowed = run.apply(BuiltIn::Production);
            let kept = narrowed.taken.iter().all(|(_, how)| *how == Taken::Kept);
            assert!(kept, "{at}: {:?}", narrowed.taken);
            // Level 4 was on, or waits for a yes.
            match narrowed.next {
                PresetNext::Done => assert!(everything, "{at}"),
                PresetNext::Ask(about) => {
                    assert!(!everything, "{at}");
                    assert_eq!(about.opens, [Opening::LevelOn(Level::Run)], "{at}");
                }
                PresetNext::NotNow(gives) => {
                    assert!(!everything && vault == Vault::Locked, "{at}");
                    assert_eq!(gives, Gives::VaultLocked);
                }
                other => panic!("{at}: {other:?}"),
            }
            let looser = |run: &Run| {
                let plan = BuiltIn::Production.preset().plan(&run.posture());
                plan.deviation().looser
            };
            assert_eq!(looser(&run), [], "{at}");
            assert!(!run.gate.standing_counts(), "{at}");
            drop(run);

            let run = begin(&mut setup);
            assert_eq!(
                run.gate.chosen_preset(),
                Some(PresetId::BuiltIn(BuiltIn::Production)),
                "{at}"
            );
            assert!(!run.gate.standing_counts(), "{at}: restarted");
            setup.open_again();
            run.gate.settle_seals();
            assert_eq!(looser(&run), [], "{at}: restarted and opened");
            let levels = run.gate.settings().levels;
            assert!(levels.read && !levels.navigate && !levels.write, "{at}");
            assert!(!run.gate.developer().on, "{at}");
        }
    }
}

/// A preset clicked while the vault was never open in this run. The register is
/// not read, so the approvals rest only because nobody can tell. Fails if that
/// is taken for the user's word, and they count once the vault is open.
#[test]
fn a_click_before_the_vault_was_ever_open_holds_once_it_is() {
    let mut setup = Setup::new(Vault::Locked);
    let run = begin(&mut setup);
    open_everything(&run);
    setup.lock_if_locked();
    let run = begin(&mut setup);
    let narrowed = run.apply(BuiltIn::Observe);
    assert_eq!(narrowed.next, PresetNext::Done, "{:?}", narrowed.taken);
    setup.open_again();
    run.gate.settle_seals();
    assert!(!run.gate.standing_counts());
    assert!(run.holds(BuiltIn::Observe), "{:?}", run.posture());
}

/// One yes for the list, and the wider part ends with the run. Fails if the
/// developer mode is on after a restart, or if a level opens by itself.
#[test]
fn open_development_opens_with_one_yes_and_ends_with_the_run() {
    for vault in [Vault::Open, Vault::Absent, Vault::Ended] {
        let mut setup = Setup::new(vault);
        let run = begin(&mut setup);
        let about = run.asked(BuiltIn::OpenDevelopment);
        assert_eq!(
            about.opens,
            [
                Opening::DeveloperOn,
                Opening::DeveloperSshOn,
                Opening::LevelOn(Level::Write),
                Opening::LevelOn(Level::Run),
            ],
            "{vault:?}"
        );
        assert!(run.nothing_is_open(), "{vault:?}: before the yes");
        assert_eq!(run.yes_to(about.widenings), PresetOpened::All, "{vault:?}");
        assert!(run.holds(BuiltIn::OpenDevelopment), "{vault:?}");
        assert!(run.gate.developer().ssh_free(), "{vault:?}");
        assert!(run.gate.developer().off_at_start);

        let next = begin(&mut setup);
        assert!(next.nothing_is_open(), "{vault:?}: {:?}", next.posture());
        let everyday = PresetId::BuiltIn(BuiltIn::Everyday);
        assert_eq!(next.gate.chosen_preset(), Some(everyday), "{vault:?}");
        // The first window goes on.
        let still = run.gate.chosen_preset();
        assert_eq!(still, Some(PresetId::BuiltIn(BuiltIn::OpenDevelopment)));
        assert!(run.holds(BuiltIn::OpenDevelopment), "{vault:?}");
    }
}

/// From rest back to "Everyday": the yes names what counts again, and what was
/// allowed for a pane is on that list too.
#[test]
fn the_approvals_count_again_with_the_yes_that_lists_them() {
    let mut setup = Setup::new(Vault::Open);
    let run = begin(&mut setup);
    open_everything(&run);
    assert_eq!(run.apply(BuiltIn::Production).next, PresetNext::Done);
    assert!(!run.gate.standing_counts());

    let about = run.asked(BuiltIn::Everyday);
    let listed = about.widenings.iter().find_map(|what| match what {
        Widening::StandingCounts(list) => Some(list.clone()),
        _ => None,
    });
    let listed = listed.expect("the approvals");
    assert!(matches!(listed.all(), [Approval::Rule(_)]));
    assert_eq!(run.yes_to(about.widenings), PresetOpened::All);
    assert!(run.gate.standing_counts());
    let run = begin(&mut setup);
    assert!(run.gate.standing_counts(), "for good");
    assert!(!run.gate.developer().on);
}

/// A rule more since the question: the yes was to another list. Fails if the
/// list is compared only where the question is put.
#[test]
fn a_yes_to_another_list_of_approvals_opens_nothing() {
    let mut setup = Setup::new(Vault::Open);
    let run = begin(&mut setup);
    open_everything(&run);
    let _ = run.apply(BuiltIn::Observe);
    let about = run.asked(BuiltIn::Everyday);
    let rule = mimir_core::access::Allows::Command(words("make check"));
    assert!(run.gate.add_rule(&rule));
    assert_eq!(run.yes_to(about.widenings), PresetOpened::Overtaken);
    assert!(!run.gate.standing_counts() && run.nothing_is_open());
}

/// Fails if a part of the list is enough, or if a grant is left for later.
#[test]
fn a_yes_to_less_than_the_list_opens_nothing() {
    let mut setup = Setup::new(Vault::Open);
    let run = begin(&mut setup);
    for missing in 0..4 {
        let mut list = run.asked(BuiltIn::OpenDevelopment).widenings;
        list.remove(missing);
        assert_eq!(run.yes_to(list), PresetOpened::Overtaken, "{missing}");
        assert!(run.nothing_is_open(), "{missing}");
        let mut settings = run.gate.settings();
        settings.levels.run = true;
        let left = run.gate.set_settings_ticketed(settings, run.gate.clicked());
        assert!(!left, "{missing}: a grant was left");
    }
}

/// The user leaves it as it is, or takes something away while it is asked, in
/// this window or in another one. The stricter part stays.
#[test]
fn a_no_and_a_later_taking_leave_the_stricter_part_alone() {
    type Meanwhile = fn(&Setup, &Run, Ticket);
    let cases: [(&str, Meanwhile); 3] = [
        ("no", |_, run, ticket| run.gate.withdraw_widening(ticket)),
        ("here", |_, run, _| run.gate.taken_away()),
        ("there", |setup, _, _| {
            // The level the question is about: one that is off already is no
            // news to anybody.
            second(setup)
                .gate
                .take_on_machine(&[MachineItem::Level(Level::Run)]);
        }),
    ];
    for (case, meanwhile) in cases {
        let mut setup = Setup::new(Vault::Open);
        let run = begin(&mut setup);
        assert!(run.gate.set_developer_unticketed(DEVELOPER_ON));
        let about = run.asked(BuiltIn::Production);
        let ticket = Ticket(1);
        assert!(run.gate.ask_to_widen_all(ticket, about.widenings));
        meanwhile(&setup, &run, ticket);
        run.now.fetch_add(WIDENING_REST_MS, Ordering::SeqCst);
        let clicked = run.gate.clicked();
        let opened = run.gate.open_preset(ticket, AnswerWay::Click, clicked);
        assert_eq!(opened, PresetOpened::Overtaken, "{case}");
        assert!(run.nothing_is_open(), "{case}");
        assert!(!run.gate.standing_counts(), "{case}: the stricter part");
        assert_eq!(run.said().last(), Some(&PRESET_TAKEN_BACK), "{case}");
    }
}

/// The vault takes no write any more: at once, or after the first seal. Fails
/// if what had been opened by then stays, now or after a restart.
#[test]
fn a_write_that_fails_midway_leaves_nothing_open() {
    for after in [0, 1, 2] {
        let mut setup = Setup::new(Vault::Open);
        let run = begin(&mut setup);
        let about = run.asked(BuiltIn::OpenDevelopment);
        let place = setup.place.clone();
        match after {
            0 => place.set_refuse_writes(true),
            1 => {
                let full = place.clone();
                place.after_put(INDEX_NAME, move || full.set_refuse_writes(true));
            }
            _ => {
                let (next, full) = (place.clone(), place.clone());
                place.after_put(INDEX_NAME, move || {
                    let refuse = move || full.set_refuse_writes(true);
                    next.after_put(INDEX_NAME, refuse);
                });
            }
        }
        let opened = run.yes_to(about.widenings);
        if opened == PresetOpened::All {
            // Both switches of the mode were sealed: only memory was left.
            assert_eq!(after, 2);
            continue;
        }
        let PresetOpened::Failed { left_open, .. } = opened else {
            panic!("{after}: {opened:?}");
        };
        assert_eq!(left_open, [], "{after}");
        assert!(run.nothing_is_open(), "{after}: {:?}", run.posture());
        assert!(run.said().contains(&PRESET_TAKEN_BACK), "{after}");
        drop(run);
        setup.place.set_refuse_writes(false);
        let run = begin(&mut setup);
        assert!(run.nothing_is_open(), "{after}: restarted");
    }
}

/// The register is what fails: the approvals and a level held for the machine
/// are given back in one write, so none of them comes back alone.
#[test]
fn what_the_register_gives_back_comes_back_together_or_not_at_all() {
    let mut setup = Setup::new(Vault::Open);
    let run = begin(&mut setup);
    assert_eq!(run.apply(BuiltIn::Observe).next, PresetNext::Done);
    let about = run.asked(BuiltIn::Everyday);
    assert_eq!(about.opens.len(), 4);
    setup.place.set_refuse_writes(true);
    let opened = run.yes_to(about.widenings);
    assert!(matches!(opened, PresetOpened::Failed { .. }), "{opened:?}");
    assert!(run.holds(BuiltIn::Observe), "{:?}", run.posture());
    setup.place.set_refuse_writes(false);
    let run = begin(&mut setup);
    assert!(run.holds(BuiltIn::Observe), "{:?}", run.posture());
}

/// Neither the vault nor the disk keeps what the preset restricts. It holds in
/// this run, and nothing opens beside it. Not as root.
#[test]
fn nothing_opens_beside_a_restriction_that_does_not_last() {
    let mut setup = Setup::new(Vault::Open);
    let run = begin(&mut setup);
    let shown = run.shown(BuiltIn::Production);
    assert_eq!(shown.plan.opens(), [Opening::LevelOn(Level::Run)]);
    let places = [BESIDE_KIND, HELD_KIND].map(|kind| setup.directory.path().join(kind));
    let mode = |mode| {
        for place in &places {
            std::fs::create_dir_all(place).unwrap();
            std::fs::set_permissions(place, std::fs::Permissions::from_mode(mode)).unwrap();
        }
    };
    mode(0o500);
    setup.place.set_refuse_writes(true);
    let begun = run.gate.begin_preset(shown).expect("usable");
    let narrowed = run.gate.finish_preset(begun, &run.core);
    mode(0o700);
    let held = (Narrowing::StandingHeld, Taken::ThisRunOnly);
    assert!(narrowed.taken.contains(&held), "{:?}", narrowed.taken);
    assert_eq!(narrowed.next, PresetNext::NotAllTaken);
    assert!(!run.gate.standing_counts(), "in force all the same");
    assert!(run.nothing_is_open());
}

/// Finding L6: the vault is open and takes no write, and the developer mode
/// is sealed as "on, and stays on". The entry says "off", but the old file put
/// back would count again. Fails if the preset says that this part is kept, or
/// asks for something to open beside it.
#[test]
fn a_developer_mode_whose_seal_did_not_follow_is_not_called_kept() {
    for (preset, what) in [
        (BuiltIn::Production, Narrowing::DeveloperOff),
        (BuiltIn::OpenDevelopment, Narrowing::DeveloperEndsAtStart),
    ] {
        let mut setup = Setup::new(Vault::Open);
        let run = begin(&mut setup);
        open_everything(&run);
        setup.place.set_refuse_writes(true);
        let narrowed = run.apply(preset);
        setup.place.set_refuse_writes(false);
        let only_now = (what, Taken::ThisRunOnly);
        assert!(narrowed.taken.contains(&only_now), "{:?}", narrowed.taken);
        assert_eq!(narrowed.next, PresetNext::NotAllTaken, "{preset:?}");
    }
}

/// Everything stricter has its line and every opening too, the preset before
/// all of them. Fails if a word is missing, or if the name of one gets there.
#[test]
fn the_log_says_what_was_applied_opened_and_changed() {
    let mut setup = Setup::new(Vault::Open);
    let run = begin(&mut setup);
    assert_eq!(run.apply(BuiltIn::Observe).next, PresetNext::Done);
    let said = run.said();
    assert_eq!(said[0], PRESET_APPLIED, "{said:?}");
    let count = |word: &str| said.iter().filter(|said| **said == word).count();
    assert_eq!(count("machine_level_off"), 3, "{said:?}");
    assert_eq!(count("standing_held"), 1, "{said:?}");

    let from = said.len();
    run.apply_with_yes(BuiltIn::OpenDevelopment);
    let said = run.said().split_off(from);
    assert_eq!(said.first(), Some(&PRESET_APPLIED), "{said:?}");
    assert_eq!(said.last(), Some(&PRESET_OPENED), "{said:?}");
    let count = |word: &str| said.iter().filter(|said| **said == word).count();
    assert_eq!(count("standing_counts_confirmed"), 1, "{said:?}");
    assert_eq!(count("developer_mode_confirmed"), 1, "{said:?}");
    assert_eq!(count("developer_ssh_confirmed"), 1, "{said:?}");
    assert_eq!(count("level_confirmed"), 3, "{said:?}");
    let entries = run.log.entries.lock().unwrap();
    for entry in entries
        .iter()
        .filter(|entry| entry.tool.starts_with("preset_"))
    {
        let by = entry.allowed_by.as_deref().expect("which");
        assert!(["preset:observe", "preset:open_development"].contains(&by));
    }
}

/// Fails if something opens that the log does not have.
#[test]
fn a_log_that_takes_nothing_keeps_everything_closed_and_lets_the_stricter_part_through() {
    let mut setup = Setup::new(Vault::Open);
    let run = begin(&mut setup);
    run.log.room.store(0, Ordering::SeqCst);
    let narrowed = run.apply(BuiltIn::Production);
    assert_eq!(narrowed.next, PresetNext::NotLogged);
    assert!(!run.gate.standing_counts());
    assert!(run.nothing_is_open());

    // It fails at the second of the lines of the yes.
    run.log.room.store(usize::MAX, Ordering::SeqCst);
    let about = run.asked(BuiltIn::OpenDevelopment);
    let written = run.log.entries.lock().unwrap().len();
    run.log.room.store(written + 1, Ordering::SeqCst);
    assert_eq!(run.yes_to(about.widenings), PresetOpened::NotLogged);
    assert!(run.nothing_is_open());
}

/// The end is said once, by the run that keeps the window, and the name stays.
/// Fails if each start says it again, or if a mode the user has off is said to
/// have ended.
#[test]
fn the_end_of_open_development_is_in_the_log_once() {
    let mut setup = Setup::new(Vault::Open);
    let run = begin(&mut setup);
    run.apply_with_yes(BuiltIn::OpenDevelopment);
    run.gate.log_ended_preset();
    assert!(!run.said().contains(&PRESET_ENDED), "it still runs");
    for (start, wanted) in [(1, 1), (2, 0), (3, 0)] {
        let run = begin(&mut setup);
        run.gate.log_ended_preset();
        let said = run.said();
        let ends = said.iter().filter(|word| **word == PRESET_ENDED).count();
        assert_eq!(ends, wanted, "start {start}: {said:?}");
        let everyday = PresetId::BuiltIn(BuiltIn::Everyday);
        assert_eq!(run.gate.chosen_preset(), Some(everyday), "start {start}");
    }
    // Chosen, and never said yes to.
    let mut setup = Setup::new(Vault::Open);
    let _ = begin(&mut setup).apply(BuiltIn::OpenDevelopment);
    let run = begin(&mut setup);
    run.gate.log_ended_preset();
    assert!(!run.said().contains(&PRESET_ENDED));
}

/// A preset of the user's counts by its seal alone, or not at all. Fails if
/// the seal is asked for only where something opens.
#[test]
fn one_nobody_vouches_for_is_not_applied_in_part_either() {
    let mut setup = Setup::new(Vault::Open);
    let run = begin(&mut setup);
    let holds = BuiltIn::Observe.preset();
    let own = OwnPreset::named("Mine", "", holds).unwrap();
    let own = serde_json::to_value(own).unwrap();
    setup.plant(PRESET_KIND, PLANTED, &own);
    let (before, said) = (run.posture(), run.said());
    let shown = PresetShown {
        id: PresetId::Own(PLANTED.to_owned()),
        ..run.shown(BuiltIn::Observe)
    };
    assert!(run.gate.begin_preset(shown).is_err());
    // And one of Mimir's under another content than it has.
    let shown = PresetShown {
        id: PresetId::BuiltIn(BuiltIn::Everyday),
        ..run.shown(BuiltIn::Observe)
    };
    assert!(run.gate.begin_preset(shown).is_err());
    assert_eq!(run.posture(), before);
    assert_eq!(run.said(), said);
}

/// The two switches of the core move only towards the stricter side. Fails if
/// a time the user chose shorter gets longer.
#[test]
fn the_record_and_the_time_of_the_vault_are_only_bounded() {
    let mut setup = Setup::new(Vault::Open);
    let run = begin(&mut setup);
    record_level::save(&setup.store, &setup.seals, RecordLevel::Off).unwrap();
    save_auto_lock(&setup.store, &setup.seals, VaultAutoLock::After60Minutes).unwrap();
    assert_eq!(run.apply(BuiltIn::Observe).next, PresetNext::Done);
    assert_eq!(run.posture().record, RecordLevel::Actions);
    let time = run.posture().vault_lock;
    assert_eq!(time, Some(VaultAutoLock::After15Minutes));

    record_level::save(&setup.store, &setup.seals, RecordLevel::Prompts).unwrap();
    save_auto_lock(&setup.store, &setup.seals, VaultAutoLock::After5Minutes).unwrap();
    assert_eq!(run.apply(BuiltIn::Observe).next, PresetNext::Done);
    assert_eq!(run.posture().record, RecordLevel::Prompts);
    let time = run.posture().vault_lock;
    assert_eq!(time, Some(VaultAutoLock::After5Minutes));
}

/// In force in every window at once. Fails if a level goes off in the register
/// only where it was on in the window of the click.
#[test]
fn a_preset_makes_every_window_stricter_and_opens_only_its_own() {
    let mut setup = Setup::new(Vault::Open);
    let here = begin(&mut setup);
    let there = second(&setup);
    there.gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: ALL,
    });
    assert_eq!(here.apply(BuiltIn::Observe).next, PresetNext::Done);
    let levels = there.gate.settings().levels;
    assert!(levels.read && !levels.navigate && !levels.write && !levels.run);
    assert!(!there.gate.standing_counts());

    here.apply_with_yes(BuiltIn::Everyday);
    assert!(
        there.gate.standing_counts(),
        "the approvals are the machine's"
    );
    let levels = there.gate.settings().levels;
    assert!(
        !levels.navigate && !levels.write && !levels.run,
        "{levels:?}"
    );
}

/// No client applies one or hears of one (`docs/SPEC.md`, "Kein Werkzeug").
#[test]
fn no_tool_knows_a_preset() {
    for name in Tool::NAMES {
        assert!(
            !name.contains("preset") && !name.contains("standing"),
            "{name}"
        );
    }
}

/// With nothing to do for the mode, its switches still end at the next start.
#[test]
fn every_preset_has_the_developer_mode_end_at_the_next_start() {
    for preset in BuiltIn::ALL {
        let mut setup = Setup::new(Vault::Open);
        let run = begin(&mut setup);
        let _ = run.apply(preset);
        let mode = run.gate.developer_switches();
        let wanted = DeveloperMode {
            on: false,
            ssh: false,
            off_at_start: true,
        };
        assert_eq!(mode, wanted, "{preset:?}");
        assert!(run.posture().standing.is_some());
        let held = run.posture().standing == Some(Standing::Held);
        assert_eq!(held, preset.preset().standing == Standing::Held);
    }
}

/// Another window whose "no" has no vault to go into: there is none, or it is
/// locked there.
fn window_without_the_vault(setup: &Setup) -> Run {
    let place = setup.place.another_window();
    let store = Arc::new(Store::open(setup.directory.path()).unwrap());
    let seals = Setup::seals_of(setup.vault, &place, &store);
    run_of(seals, store, setup.directory.path())
}

/// Finding M1 of the review of `w-p1c`. The yes waits, and the other window's
/// "no" is written beside the vault. Fails if only takings in the vault count,
/// for a level by itself, for a preset, and for a question that stood already.
#[test]
fn a_later_no_kept_beside_the_vault_voids_every_yes_from_before() {
    const LEVEL_4: MachineItem = MachineItem::Level(Level::Run);
    type CarryOut = fn(&Run, Clicked, Ticket) -> bool;
    let waits: [(&str, CarryOut); 2] = [
        ("a level", |run, clicked, _| {
            let mut settings = run.gate.settings();
            settings.levels.run = true;
            run.gate.set_settings_ticketed(settings, clicked)
        }),
        ("a preset", |run, clicked, ticket| {
            run.gate.open_preset(ticket, AnswerWay::Click, clicked) == PresetOpened::All
        }),
    ];
    for vault in [Vault::Absent, Vault::Open] {
        for (what, carry_out) in waits {
            let at = format!("{vault:?}, {what}");
            let mut setup = Setup::new(vault);
            let here = begin(&mut setup);
            let there = window_without_the_vault(&setup);
            let ticket = Ticket(1);
            if what == "a preset" {
                let list = here.asked(BuiltIn::Production).widenings;
                assert!(here.gate.ask_to_widen_all(ticket, list), "{at}");
                here.now.fetch_add(WIDENING_REST_MS, Ordering::SeqCst);
            } else {
                assert!(here
                    .gate
                    .ask_to_widen(ticket, Widening::LevelOn(Level::Run)));
                here.now.fetch_add(WIDENING_REST_MS, Ordering::SeqCst);
                let yes = here.gate.confirm_widening(ticket, AnswerWay::Click);
                assert!(yes.is_ok(), "{at}");
            }
            let clicked = here.gate.clicked();
            there.gate.take_on_machine(&[LEVEL_4]);
            assert!(!carry_out(&here, clicked, ticket), "{at}");
            assert!(!here.gate.settings().levels.run, "{at}");
            drop((here, there));
            let run = begin(&mut setup);
            assert!(
                run.gate.machine_in_force().is_taken(LEVEL_4),
                "{at}: it stays"
            );
        }
    }
}

/// The question stood when the other window said no, and this one has seen that
/// since. Fails if the yes to the older question counts as the later word.
#[test]
fn a_no_in_another_window_ends_the_question_about_one_thing_too() {
    let mut setup = Setup::new(Vault::Absent);
    let here = begin(&mut setup);
    let there = window_without_the_vault(&setup);
    let _ = here.gate.clicked();
    assert!(here
        .gate
        .ask_to_widen(Ticket(1), Widening::LevelOn(Level::Run)));
    there
        .gate
        .take_on_machine(&[MachineItem::Level(Level::Run)]);
    let _ = here.gate.settings();
    here.now.fetch_add(WIDENING_REST_MS, Ordering::SeqCst);
    assert!(here
        .gate
        .confirm_widening(Ticket(1), AnswerWay::Click)
        .is_err());
    // Asked again it is the later word.
    assert!(here
        .gate
        .ask_to_widen(Ticket(2), Widening::LevelOn(Level::Run)));
    here.now.fetch_add(WIDENING_REST_MS, Ordering::SeqCst);
    assert!(here
        .gate
        .confirm_widening(Ticket(2), AnswerWay::Click)
        .is_ok());
    let mut settings = here.gate.settings();
    settings.levels.run = true;
    assert!(here
        .gate
        .set_settings_ticketed(settings, here.gate.clicked()));
}

/// Two yes of this window in a row: its own writes are no "no" of another one.
#[test]
fn an_own_yes_beside_the_vault_does_not_void_the_next_one() {
    let mut setup = Setup::new(Vault::Absent);
    let run = begin(&mut setup);
    let items = [Level::Navigate, Level::Write].map(MachineItem::Level);
    run.gate.take_on_machine(&items);
    let (first, second) = (run.gate.clicked(), run.gate.clicked());
    assert!(run.gate.give_on_machine_unticketed(&items[..1], first));
    assert!(run.gate.give_on_machine_unticketed(&items[1..], second));
}

/// Finding M2. The window of the click knows the developer mode as off from its
/// start, its vault is locked, and another window has the mode on with SSH.
/// Fails if the preset goes by what this window remembers.
#[test]
fn a_stricter_preset_ends_the_developer_mode_of_another_window() {
    for writable in [true, false] {
        let mut setup = Setup::new(Vault::Open);
        let here = begin(&mut setup);
        assert_eq!(here.apply(BuiltIn::Observe).next, PresetNext::Done);
        let place = setup.place.another_window();
        place.unlock();
        let store = Arc::new(Store::open(setup.directory.path()).unwrap());
        let there = run_of(Seals::new(place.clone()), store, setup.directory.path());
        let _ = there.posture();
        place.lock();
        here.apply_with_yes(BuiltIn::OpenDevelopment);
        assert!(here.gate.developer().ssh_free());

        let kind = setup.directory.path().join(DEVELOPER_KIND);
        let mode = |mode| std::fs::set_permissions(&kind, std::fs::Permissions::from_mode(mode));
        if !writable {
            mode(0o500).unwrap();
        }
        let narrowed = there.apply(BuiltIn::Production);
        mode(0o700).unwrap();
        let of_the_mode = narrowed.taken.iter().filter(|(what, _)| {
            matches!(what, Narrowing::DeveloperOff | Narrowing::DeveloperSshOff)
        });
        let kept: Vec<Taken> = of_the_mode.map(|(_, how)| *how).collect();
        if writable {
            assert_eq!(kept, [Taken::Kept; 2]);
            assert!(!here.gate.developer().on, "off in the other window");
            assert_eq!(narrowed.next, PresetNext::NotNow(Gives::VaultLocked));
        } else {
            assert_eq!(kept, [Taken::ThisRunOnly; 2], "said plainly");
            assert_eq!(narrowed.next, PresetNext::NotAllTaken);
        }
        assert_eq!(there.said().last(), Some(&PRESET_PARTLY));
    }
}
