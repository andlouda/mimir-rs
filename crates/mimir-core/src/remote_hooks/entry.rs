//! What stands on a host for Mimir's checking hook, against what its
//! profile says (finding S4 of the second review of 24 December 2026).
//!
//! The mode of the hook, its bar list and the kind of agents reach a host
//! only as words of the entry a setup writes. The pages showed the wish of
//! the profile; nothing compared it with the entry. Here an entry is read
//! back into what it says ([`parts_of`]), what the core last read on a host
//! is kept as that ([`SeenChecks`]), and it is held against what a setup
//! would write now ([`SeenChecks::against`]).

use mimir_proto::ssh::HostAgents;
use mimir_proto::HostCheckEntry;
use serde_json::Value;

use super::{
    check_command, hooks_of, is_mimirs_check, judge, program_in, remove_checking,
    socket_directory, todays_check_prefix, HookSender, HostFile, HostSettings,
};
use crate::claude_hooks::{self, shell_word};

/// What a checking entry of today's form says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckParts {
    /// The checker it starts.
    pub checker: HookSender,
    /// The kind of agents it is for.
    pub agents: HostAgents,
    /// The directory of Mimir's sockets on the host it names.
    pub directory: String,
    /// The bar list it carries, as the word of the entry
    /// ([`mimir_judge::bar::to_word`]); `None` for the usual mode.
    pub bar: Option<String>,
}

/// A word of a command without the single quotes around it.
fn unquoted(word: &str) -> &str {
    word.strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
        .unwrap_or(word)
}

/// What a command says if it is one [`super::check_command_with`] writes
/// today, for whichever checker, kind of agents, directory and bar list:
/// those are read from its first word behind the shell and from its last
/// ones, and the command is then compared whole. `None` for anything else.
pub(super) fn parts_of(command: &str) -> Option<CheckParts> {
    // A bar list stands last; it is one only if it reads back the same.
    let (command, bar) = match command.rsplit_once(' ') {
        Some((before, last)) => {
            let word = unquoted(last);
            match mimir_judge::bar::from_word(word) {
                Some(_) if shell_word(word) == last => (before, Some(word.to_owned())),
                _ => (command, None),
            }
        }
        None => (command, None),
    };
    let run = command.strip_prefix(&todays_check_prefix())?;
    let checker = program_in(run)?;
    let (_, last) = run.rsplit_once(' ')?;
    // The directory is quoted where it has a character a shell knows.
    let directory = unquoted(last);
    let agents = HostAgents::ALL
        .into_iter()
        .find(|agents| check_command(&checker, *agents, directory).as_deref() == Some(command))?;
    Some(CheckParts {
        checker,
        agents,
        directory: directory.to_owned(),
        bar,
    })
}

/// The command of every handler in these hooks that is Mimir's checking
/// hook where Claude Code runs it for the checked tools and waits for its
/// word: in a group of `PreToolUse` with the matcher of
/// [`crate::guard::MATCHER`], with nothing beside it that could take its
/// word away ([`claude_hooks::is_plain_checking_handler`]) and with a
/// timeout that gives the shell around the checker time to answer
/// ([`claude_hooks::gives_the_checker_time`]). Whether a command is one of
/// today is not asked here.
pub(super) fn sound_checks(hooks: &Value) -> Vec<&str> {
    hooks
        .get("PreToolUse")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|group| group.get("matcher").and_then(Value::as_str) == Some(crate::guard::MATCHER))
        .filter_map(|group| group.get("hooks").and_then(Value::as_array))
        .flatten()
        .filter(|handler| {
            is_mimirs_check(handler)
                && claude_hooks::is_plain_checking_handler(handler)
                && claude_hooks::gives_the_checker_time(handler)
        })
        .filter_map(|handler| handler.get("command").and_then(Value::as_str))
        .collect()
}

/// How many rules of this list [`mimir_judge::bar::to_word`] writes into an
/// entry: what the plan of a setup tells the user.
pub(super) fn rules_written(bar: &[Vec<String>]) -> u32 {
    let word = mimir_judge::bar::to_word(bar);
    let rules = word
        .and_then(|word| mimir_judge::bar::from_word(&word))
        .map_or(0, |rules| rules.len());
    u32::try_from(rules).unwrap_or(u32::MAX)
}

/// What the profile of a host says of its checking hook now: what a setup
/// would write.
#[derive(Debug, Clone, Copy)]
pub struct WantedCheck<'a> {
    /// The checker of the host, where the core has asked for it on this
    /// connection; without one every checker fits.
    pub checker: Option<&'a HookSender>,
    pub agents: HostAgents,
    /// The bar list the entry is to carry; `None` for the usual mode.
    pub bar: Option<&'a [Vec<String>]>,
}

/// What the core last read of Mimir's checking hook in the settings file of
/// a host. What a host says is data: only what reads back as an entry of
/// Mimir's is kept, as what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenChecks {
    /// The directory of Mimir's sockets below the home the host named.
    directory: String,
    /// A checking handler of Mimir's, of whatever form and wherever in the
    /// hooks, stands in the file.
    any: bool,
    /// What each handler says that checks today ([`sound_checks`],
    /// [`parts_of`]).
    sound: Vec<CheckParts>,
    /// The file says that no hook of it runs: none of them checks
    /// (finding M3 of the review of 26 December 2026).
    switched_off: bool,
}

impl SeenChecks {
    /// What these settings of a host hold. `None` where that cannot be
    /// said: the file is no settings file, cannot be read, or was not
    /// looked at because `~/.claude` is a link.
    pub fn of(settings: &HostSettings) -> Option<Self> {
        if matches!(settings.file, HostFile::DirectoryLink) {
            return None;
        }
        let judged = judge(&settings.file);
        if judged.problem.is_some() {
            return None;
        }
        let hooks = hooks_of(judged.object.as_ref());
        Some(Self {
            directory: socket_directory(&settings.home),
            any: remove_checking(&hooks) != hooks,
            sound: sound_checks(&hooks)
                .into_iter()
                .filter_map(parts_of)
                .collect(),
            switched_off: settings.file.switches_hooks_off(),
        })
    }

    /// What the checking entry of today's form on the host says itself:
    /// the kind of agents it is for, and whether it carries a bar list
    /// ("only bar"). `None` where no such entry stands there. This is the
    /// host's word, whatever the profile says.
    pub fn says(&self) -> Option<(HostAgents, bool)> {
        self.sound
            .first()
            .map(|parts| (parts.agents, parts.bar.is_some()))
    }

    /// Whether a checking handler of Mimir's, of whatever form, stands in
    /// the file.
    pub fn any(&self) -> bool {
        self.any
    }

    /// Whether the file says that no hook of it runs.
    pub fn switched_off(&self) -> bool {
        self.switched_off
    }

    /// How what was read stands against what the profile says now: `wanted`
    /// is what a setup would write, `None` where the profile does not check
    /// (or does not report at all).
    /// An entry in a file that switches its hooks off is not the one of the
    /// profile, however it reads: nothing is checked by it.
    pub fn against(&self, wanted: Option<WantedCheck<'_>>) -> HostCheckEntry {
        match self.entry_against(wanted) {
            HostCheckEntry::AsProfile if wanted.is_some() && self.switched_off => {
                HostCheckEntry::Other
            }
            found => found,
        }
    }

    /// [`SeenChecks::against`] for the entry alone, whether hooks run or
    /// not.
    pub(super) fn entry_against(&self, wanted: Option<WantedCheck<'_>>) -> HostCheckEntry {
        let Some(wanted) = wanted else {
            return if self.any {
                HostCheckEntry::Other
            } else {
                HostCheckEntry::AsProfile
            };
        };
        let bar = match wanted.bar.map(mimir_judge::bar::to_word) {
            None => None,
            Some(Some(word)) => Some(word),
            // No entry can hold this list whole, so none on the host is the
            // one of the profile, least of all one without a list.
            Some(None) if self.any => return HostCheckEntry::Other,
            Some(None) => return HostCheckEntry::Missing,
        };
        let fits = |parts: &CheckParts| {
            parts.agents == wanted.agents
                && parts.directory == self.directory
                && parts.bar == bar
                && wanted
                    .checker
                    .is_none_or(|checker| parts.checker == *checker)
        };
        if self.sound.iter().any(fits) {
            HostCheckEntry::AsProfile
        } else if self.any {
            HostCheckEntry::Other
        } else {
            HostCheckEntry::Missing
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{add_checking_with, check_command_with, plan_checked, Checking};
    use super::*;
    use mimir_proto::{HookSenderKind, HostHooksChange};

    const HOME: &str = "/home/dev";

    fn python() -> HookSender {
        HookSender {
            kind: HookSenderKind::Python3,
            path: "/usr/bin/python3".to_owned(),
        }
    }

    fn perl() -> HookSender {
        HookSender {
            kind: HookSenderKind::Perl,
            path: "/usr/bin/perl".to_owned(),
        }
    }

    fn settings(file: HostFile) -> HostSettings {
        HostSettings {
            home: HOME.to_owned(),
            claude_found: true,
            file,
            backup: HostFile::Missing,
        }
    }

    /// The settings of a host after a setup with this checking.
    fn set_up(checking: Checking<'_>) -> HostSettings {
        let planned = plan_checked(
            "p",
            "t",
            HostHooksChange::SetUp,
            &settings(HostFile::Missing),
            Some(&perl()),
            checking,
        )
        .expect("a plan");
        settings(HostFile::Regular(planned.after.expect("a file")))
    }

    fn wanted<'a>(
        checker: &'a HookSender,
        agents: HostAgents,
        bar: Option<&'a [Vec<String>]>,
    ) -> Option<WantedCheck<'a>> {
        Some(WantedCheck {
            checker: Some(checker),
            agents,
            bar,
        })
    }

    /// Guards `parts_of`: a command read back says the checker, the kind of
    /// agents, the directory and the list it was written with. With the bar
    /// word dropped from what is read (as `is_whole_check` did), the last
    /// assertion of the loop fails.
    #[test]
    fn an_entry_reads_back_as_what_it_was_written_with() {
        let bar = mimir_judge::bar::destructive();
        let directory = socket_directory(HOME);
        for checker in [python(), perl()] {
            for agents in HostAgents::ALL {
                for list in [None, Some(bar.as_slice())] {
                    let command = check_command_with(&checker, agents, &directory, list).unwrap();
                    let parts = parts_of(&command).expect("an entry of today");
                    assert_eq!(parts.checker, checker);
                    assert_eq!(parts.agents, agents);
                    assert_eq!(parts.directory, directory);
                    assert_eq!(parts.bar, list.and_then(mimir_judge::bar::to_word));
                }
            }
        }
        assert_eq!(parts_of("/bin/sh -c 'exit 0' mimir-check x"), None);
    }

    /// Finding S4, the scenario of the review: a host set up in the usual
    /// mode, then "only bar" switched on in the profile and saved. Nothing
    /// on the host changed, and the page must not say "only bar".
    ///
    /// Guards the comparison of `bar` (and `agents`) in
    /// [`SeenChecks::against`]: with `parts.bar == bar` taken out, the
    /// entry of the usual mode counts as the one the profile wants, and the
    /// assertions for `Other` fail.
    #[test]
    fn a_host_that_still_has_the_entry_of_another_mode_is_told_from_one_set_up_anew() {
        let (checker, bar) = (python(), mimir_judge::bar::destructive());
        let usual = SeenChecks::of(&set_up(Checking::With(&checker, HostAgents::Autonomous)))
            .expect("a settings file");
        let only_bar = SeenChecks::of(&set_up(Checking::OnlyBar(
            &checker,
            HostAgents::Autonomous,
            &bar,
        )))
        .expect("a settings file");

        let wants_usual = wanted(&checker, HostAgents::Autonomous, None);
        let wants_bar = wanted(&checker, HostAgents::Autonomous, Some(&bar));
        assert_eq!(usual.against(wants_usual), HostCheckEntry::AsProfile);
        assert_eq!(only_bar.against(wants_bar), HostCheckEntry::AsProfile);
        // The profile was changed, the host was not set up anew: both ways.
        assert_eq!(usual.against(wants_bar), HostCheckEntry::Other);
        assert_eq!(only_bar.against(wants_usual), HostCheckEntry::Other);
        // Another list than the one in the entry.
        let shorter = vec![vec!["rm".to_owned()]];
        assert_eq!(
            only_bar.against(wanted(&checker, HostAgents::Autonomous, Some(&shorter))),
            HostCheckEntry::Other
        );
        // Another kind of agents, another checker.
        assert_eq!(
            usual.against(wanted(&checker, HostAgents::Personal, None)),
            HostCheckEntry::Other
        );
        assert_eq!(
            usual.against(wanted(&perl(), HostAgents::Autonomous, None)),
            HostCheckEntry::Other
        );
        // A checker the core has not asked for yet: every one fits.
        let any_checker = Some(WantedCheck {
            checker: None,
            agents: HostAgents::Autonomous,
            bar: None,
        });
        assert_eq!(usual.against(any_checker), HostCheckEntry::AsProfile);
        // The profile no longer checks, the entry is still there.
        assert_eq!(usual.against(None), HostCheckEntry::Other);
    }

    /// Finding H2 of the review of 25 December 2026: a list of more rules
    /// than an entry holds makes no plan, and an entry that is there never
    /// counts as the one of the profile.
    ///
    /// Fails if [`mimir_judge::bar::to_word`] cuts the list instead of giving
    /// `None`, or if [`SeenChecks::against`] takes "no word" for "no list".
    #[test]
    fn a_list_no_entry_can_hold_whole_is_refused_and_not_shortened() {
        let checker = python();
        let mut long = mimir_judge::bar::destructive();
        while long.len() <= mimir_judge::bar::MAX_BARS {
            long.push(vec![format!("tool{}", long.len())]);
        }
        let agents = HostAgents::Autonomous;
        let refused = plan_checked(
            "p",
            "t",
            HostHooksChange::SetUp,
            &settings(HostFile::Missing),
            Some(&perl()),
            Checking::OnlyBar(&checker, agents, &long),
        );
        assert_eq!(refused, Err(super::super::PlanError::BarNotWhole));
        let usual = SeenChecks::of(&set_up(Checking::With(&checker, agents))).expect("a file");
        let wants = wanted(&checker, agents, Some(&long));
        assert_eq!(usual.against(wants), HostCheckEntry::Other);
        long.pop();
        let whole = SeenChecks::of(&set_up(Checking::OnlyBar(&checker, agents, &long)));
        let wants = wanted(&checker, agents, Some(&long));
        assert_eq!(
            whole.expect("a file").against(wants),
            HostCheckEntry::AsProfile
        );
    }

    /// Guards the three other answers: no entry where the profile checks is
    /// `Missing` (never `AsProfile`), no entry where it does not is as the
    /// profile says, and a file that cannot be judged says nothing.
    #[test]
    fn a_host_without_an_entry_and_a_file_that_cannot_be_read_are_said_as_such() {
        let checker = python();
        let reporting = SeenChecks::of(&set_up(Checking::Off)).expect("a settings file");
        assert_eq!(
            reporting.against(wanted(&checker, HostAgents::Personal, None)),
            HostCheckEntry::Missing
        );
        assert_eq!(reporting.against(None), HostCheckEntry::AsProfile);
        let none = SeenChecks::of(&settings(HostFile::Missing)).expect("no file is no hooks");
        assert_eq!(none.against(None), HostCheckEntry::AsProfile);
        for file in [
            HostFile::Regular(b"not json".to_vec()),
            HostFile::Unreadable,
            HostFile::TooLarge,
            HostFile::Other,
            HostFile::DirectoryLink,
        ] {
            assert_eq!(SeenChecks::of(&settings(file.clone())), None, "{file:?}");
        }
    }

    /// Finding S4: the plan of a setup in "only bar" had no row "also
    /// checks" and named neither the mode nor the list; only its JSON did.
    ///
    /// Guards the fields `checking`, `checking_mode` and `bar_rules` in
    /// `plan_recorded`: with `checking` true for `Checking::With` alone, the
    /// first assertion for "only bar" fails.
    #[test]
    fn the_plan_of_a_setup_says_that_only_bar_checks_too_and_names_mode_and_list() {
        use mimir_proto::ssh::HookMode;
        let (checker, bar) = (python(), mimir_judge::bar::destructive());
        let plan = |change: HostHooksChange, checking: Checking<'_>| {
            let nothing = settings(HostFile::Missing);
            plan_checked("p", "t", change, &nothing, Some(&perl()), checking)
                .expect("a plan")
                .plan
        };
        let set_up = HostHooksChange::SetUp;
        let only = plan(
            set_up,
            Checking::OnlyBar(&checker, HostAgents::Autonomous, &bar),
        );
        assert!(
            only.checking,
            "only bar writes the hook and the deny rules too"
        );
        assert_eq!(only.checking_mode, Some(HookMode::OnlyBar));
        assert_eq!(only.bar_rules, Some(u32::try_from(bar.len()).unwrap()));

        let usual = plan(set_up, Checking::With(&checker, HostAgents::Personal));
        assert!(usual.checking);
        assert_eq!(usual.checking_mode, Some(HookMode::AskAtDangers));
        assert_eq!(usual.bar_rules, None);

        let reporting = plan(set_up, Checking::Off);
        assert!(!reporting.checking);
        assert_eq!((reporting.checking_mode, reporting.bar_rules), (None, None));
        // A removal writes no hook, whatever the profile says.
        let removal = plan(
            HostHooksChange::Remove,
            Checking::OnlyBar(&checker, HostAgents::Autonomous, &bar),
        );
        assert!(!removal.checking);
        assert_eq!((removal.checking_mode, removal.bar_rules), (None, None));
    }

    /// An entry of today's words with a timeout that lets Claude Code go on
    /// before the checker answers does not check: it is Mimir's, and a
    /// setup replaces it.
    ///
    /// Guards the use of [`sound_checks`] in [`SeenChecks::of`]: with every
    /// handler of Mimir's read instead, this entry counts as the profile's.
    #[test]
    fn an_entry_claude_code_would_not_wait_for_is_not_the_one_the_profile_wants() {
        let checker = python();
        let directory = socket_directory(HOME);
        let hooks = add_checking_with(
            &Value::Null,
            &checker,
            HostAgents::Personal,
            &directory,
            None,
        )
        .unwrap();
        let mut short = hooks.clone();
        short["PreToolUse"][0]["hooks"][0]["timeout"] = Value::from(1);
        let file = |hooks: &Value| {
            let whole = serde_json::json!({ "hooks": hooks });
            settings(HostFile::Regular(serde_json::to_vec(&whole).unwrap()))
        };
        let wants = wanted(&checker, HostAgents::Personal, None);
        assert_eq!(
            SeenChecks::of(&file(&hooks)).unwrap().against(wants),
            HostCheckEntry::AsProfile
        );
        assert_eq!(
            SeenChecks::of(&file(&short)).unwrap().against(wants),
            HostCheckEntry::Other
        );
    }
}
