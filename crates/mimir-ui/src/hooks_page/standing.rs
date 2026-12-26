//! What stands on an SSH host of Mimir's, on the page "Hooks": the words
//! for what the core read there (docs/SPEC.md, "Was auf einem Host steht";
//! findings H1, M1, M2, T5 and S3 of the audit of 25 December 2026).
//!
//! The page said "Checking: on" and a level of the record from the
//! switches of the profile. Here every part of Mimir's hooks on a host gets
//! its sentence from [`HostStanding`], which the core makes from the
//! settings file as it read it: as the profile says, wanted and not on the
//! host, on the host and not wanted, on the host otherwise, or not read at
//! all. The page compares nothing and reads no host; it has no words of its
//! own about what a host has.
//!
//! The plan of a removal lists everything of Mimir's on the host with what
//! goes and what stays, and why ([`HostInventory`]). The note about
//! checking in the rail is built from the hosts shown: what it says for a
//! personal and for an autonomous host, for "asks" and for "only bars".

use gpui::{div, prelude::*, AnyElement, Div};
use mimir_proto::ssh::{HookMode, HostAgents};
use mimir_proto::{
    CheckState, HostChecking, HostFileRead, HostHooksPlan, HostInventory, HostStanding, HostThing,
    HostThingRow, KeptRules, KeptRulesWhy, PartStanding, StaysWhy,
};
use rust_i18n::t;

use super::host::json_lines;
use super::{
    agents_word, marked, prose_row, record_level_text, value_row, HooksPage, HostView, TabStops,
    FAILED_MARK, KEPT_MARK, MISSING_MARK, ON_MARK,
};
use crate::ai_page::as_data;

/// At most this many lines of the member `hooks` of a host are shown; the
/// page says how many more there are.
pub const MEMBER_LINES: usize = 400;

/// A part of Mimir's hooks on a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Reporting,
    Checking,
    Recording,
    Deny,
}

impl Part {
    pub const ALL: [Self; 4] = [Self::Reporting, Self::Checking, Self::Recording, Self::Deny];

    /// Its word in a selector.
    fn word(self) -> &'static str {
        match self {
            Self::Reporting => "reporting",
            Self::Checking => "checking",
            Self::Recording => "recording",
            Self::Deny => "deny",
        }
    }

    /// Its name as the row has it.
    fn title(self) -> String {
        match self {
            Self::Reporting => t!("hooks.stands_reporting").into_owned(),
            Self::Checking => t!("hooks.stands_checking").into_owned(),
            Self::Recording => t!("hooks.stands_recording").into_owned(),
            Self::Deny => t!("hooks.stands_deny").into_owned(),
        }
    }

    fn of(self, standing: &HostStanding) -> PartStanding {
        match self {
            Self::Reporting => standing.reporting,
            Self::Checking => standing.checking,
            Self::Recording => standing.recording,
            Self::Deny => standing.deny,
        }
    }
}

/// How the checking entry on the host decides, in a few words; an entry
/// that says nothing this build reads is "of another version".
fn mode_word(mode: Option<HookMode>) -> String {
    match mode {
        Some(HookMode::AskAtDangers) => t!("hooks.stands_mode_ask").into_owned(),
        Some(HookMode::OnlyBar) => t!("hooks.stands_mode_only_bar").into_owned(),
        None => t!("hooks.stands_mode_other_version").into_owned(),
    }
}

/// The level the recording entries on the host name; "not whole" where
/// they name none.
fn level_word(standing: &HostStanding) -> String {
    match standing.recorded {
        Some(level) => record_level_text(level),
        None => t!("hooks.stands_level_not_whole").into_owned(),
    }
}

/// Whether the core has read the settings file of the host, with the mark.
pub fn read_text(standing: &HostStanding, connected: bool) -> (&'static str, String) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok());
    read_text_at(standing, connected, now)
}

/// From how many minutes on the page says how old a reading is.
pub const AGE_SAID_FROM_MINUTES: u64 = 3;

/// [`read_text`] at this time (milliseconds since the Unix epoch). A
/// reading that is [`AGE_SAID_FROM_MINUTES`] old or older says its age: the
/// core reads again only while the window asks and the connection stands,
/// and what stands here is as old as its last try (finding HT-L11 of the
/// review of 25 December 2026). Without a time nothing is said of the age.
pub fn read_text_at(
    standing: &HostStanding,
    connected: bool,
    now: Option<u64>,
) -> (&'static str, String) {
    let (mark, text) = match standing.read {
        HostFileRead::NotRead => (KEPT_MARK, t!("hooks.stands_not_read").into_owned()),
        HostFileRead::CannotBeRead => (FAILED_MARK, t!("hooks.stands_unreadable").into_owned()),
        HostFileRead::Read if standing.writing => {
            (FAILED_MARK, t!("hooks.stands_writing").into_owned())
        }
        HostFileRead::Read if connected => (ON_MARK, t!("hooks.stands_read").into_owned()),
        HostFileRead::Read => (KEPT_MARK, t!("hooks.stands_read_offline").into_owned()),
    };
    let minutes = now
        .zip(standing.read_at)
        .and_then(|(now, read_at)| now.checked_sub(read_at))
        .map(|age| age / 60_000)
        .filter(|minutes| *minutes >= AGE_SAID_FROM_MINUTES);
    match minutes {
        // A reading that is old is no longer "read" with a tick.
        Some(minutes) => (
            if mark == ON_MARK { KEPT_MARK } else { mark },
            format!("{text} {}", t!("hooks.stands_read_age", minutes = minutes)),
        ),
        None => (mark, text),
    }
}

/// What a surface may say of one part of Mimir's hooks on a host. A total
/// function of what the core read and what the profile wants: the one way
/// to "on" is a file that was read and holds what the profile says (finding
/// HT-M1 of the review of 25 December 2026: where the core said "unknown"
/// the pages went on saying the wish of the profile as the state of the
/// host).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    /// Read, and the host has what the profile wants.
    On,
    /// Read, the profile wants none and the host has none.
    Off,
    /// The file was not read in this run.
    NotKnown,
    /// The file cannot be read, or this part of it cannot be judged.
    CannotBeRead,
    /// Read, and the host stands otherwise than the profile says.
    Differs(PartStanding),
}

/// [`Said`] for a part of this standing; `wanted` is the switch of the
/// profile for that part.
pub fn said(standing: &HostStanding, part: PartStanding, wanted: bool) -> Said {
    match (standing.read, part) {
        (HostFileRead::NotRead, _) => Said::NotKnown,
        (HostFileRead::CannotBeRead, _) | (HostFileRead::Read, PartStanding::Unknown) => {
            Said::CannotBeRead
        }
        (HostFileRead::Read, PartStanding::AsWanted) if wanted => Said::On,
        (HostFileRead::Read, PartStanding::AsWanted) => Said::Off,
        (HostFileRead::Read, other) => Said::Differs(other),
    }
}

/// The sentence of a row for a host whose file was not read or cannot be
/// read: that it is not known, what the profile says, and what to do.
/// `None` where the file was read.
pub fn not_known_text(standing: &HostStanding, wanted: bool) -> Option<(&'static str, String)> {
    let wish = if wanted {
        t!("hooks.wish_on").into_owned()
    } else {
        t!("hooks.wish_off").into_owned()
    };
    match standing.read {
        HostFileRead::Read => None,
        HostFileRead::NotRead => Some((
            KEPT_MARK,
            t!("hooks.host_not_known", wish = wish).into_owned(),
        )),
        HostFileRead::CannotBeRead => Some((
            FAILED_MARK,
            t!("hooks.host_cannot_be_read", wish = wish).into_owned(),
        )),
    }
}

/// One part of Mimir's hooks on the host in a sentence, with its mark: a
/// tick where the host has what the profile says, a dash where both have
/// nothing, a cross where they disagree, a dot where nothing is known.
pub fn part_text(part: Part, standing: &HostStanding) -> (&'static str, String) {
    let (on, all) = (standing.reporting_on, standing.reporting_all);
    let (rules, rules_all) = (standing.deny_rules, standing.deny_all);
    let mode = mode_word(standing.checking_mode);
    let level = level_word(standing);
    let none = || (MISSING_MARK, t!("hooks.stands_none_wanted").into_owned());
    match (part, part.of(standing)) {
        (_, PartStanding::Unknown) => (KEPT_MARK, t!("hooks.stands_unknown").into_owned()),
        (_, PartStanding::SwitchedOff) => {
            (FAILED_MARK, t!("hooks.stands_switched_off").into_owned())
        }

        (Part::Reporting, PartStanding::AsWanted) if on == 0 => none(),
        (Part::Reporting, PartStanding::AsWanted) => (
            ON_MARK,
            t!("hooks.stands_reporting_on", on = on, all = all).into_owned(),
        ),
        (Part::Reporting, PartStanding::WantedNotOnHost) => (
            FAILED_MARK,
            t!("hooks.stands_reporting_missing").into_owned(),
        ),
        (Part::Reporting, PartStanding::OnHostNotWanted) => (
            FAILED_MARK,
            t!("hooks.stands_reporting_unwanted", on = on, all = all).into_owned(),
        ),
        (Part::Reporting, PartStanding::Other) => (
            FAILED_MARK,
            t!("hooks.stands_reporting_other", on = on, all = all).into_owned(),
        ),

        (Part::Checking, PartStanding::AsWanted) => match standing.checking_agents {
            Some(agents) => (
                ON_MARK,
                t!(
                    "hooks.stands_checking_on",
                    mode = mode,
                    agents = agents_word(agents)
                )
                .into_owned(),
            ),
            None => none(),
        },
        (Part::Checking, PartStanding::WantedNotOnHost) => (
            FAILED_MARK,
            t!("hooks.stands_checking_missing").into_owned(),
        ),
        (Part::Checking, PartStanding::OnHostNotWanted) => (
            FAILED_MARK,
            t!("hooks.stands_checking_unwanted", mode = mode).into_owned(),
        ),
        (Part::Checking, PartStanding::Other) => (
            FAILED_MARK,
            t!("hooks.stands_checking_other", mode = mode).into_owned(),
        ),

        (Part::Recording, PartStanding::AsWanted) if standing.recorded.is_none() => none(),
        (Part::Recording, PartStanding::AsWanted) => (
            ON_MARK,
            t!("hooks.stands_recording_on", level = level).into_owned(),
        ),
        (Part::Recording, PartStanding::WantedNotOnHost) => (
            FAILED_MARK,
            t!("hooks.stands_recording_missing").into_owned(),
        ),
        (Part::Recording, PartStanding::OnHostNotWanted) => (
            FAILED_MARK,
            t!("hooks.stands_recording_unwanted", level = level).into_owned(),
        ),
        (Part::Recording, PartStanding::Other) => (
            FAILED_MARK,
            t!("hooks.stands_recording_other", level = level).into_owned(),
        ),

        (Part::Deny, PartStanding::AsWanted) if rules == 0 => none(),
        (Part::Deny, PartStanding::AsWanted) if rules == rules_all => (
            ON_MARK,
            t!("hooks.stands_deny_on", rules = rules, all = rules_all).into_owned(),
        ),
        // Rules without a checking entry of Mimir's: the user's own.
        (Part::Deny, PartStanding::AsWanted) => (
            MISSING_MARK,
            t!("hooks.stands_deny_yours", rules = rules).into_owned(),
        ),
        (Part::Deny, PartStanding::WantedNotOnHost) => (
            FAILED_MARK,
            t!("hooks.stands_deny_missing", all = rules_all).into_owned(),
        ),
        (Part::Deny, PartStanding::OnHostNotWanted) => (
            FAILED_MARK,
            t!("hooks.stands_deny_unwanted", rules = rules, all = rules_all).into_owned(),
        ),
        (Part::Deny, PartStanding::Other) => (
            FAILED_MARK,
            t!("hooks.stands_deny_other", rules = rules, all = rules_all).into_owned(),
        ),
    }
}

/// The few words of a part that stands otherwise on the host than the
/// profile says, for the row "In short"; `None` where the two agree or
/// nothing is known, and the row says what it always said.
pub fn short_word(part: PartStanding) -> Option<String> {
    Some(match part {
        PartStanding::WantedNotOnHost => t!("hooks.three_wanted_missing").into_owned(),
        PartStanding::OnHostNotWanted => t!("hooks.three_unwanted").into_owned(),
        PartStanding::Other => t!("hooks.three_other").into_owned(),
        PartStanding::SwitchedOff => t!("hooks.three_switched_off").into_owned(),
        PartStanding::Unknown | PartStanding::AsWanted => return None,
    })
}

/// The few words of a part for the row "In short" where the core answered
/// about the host: `None` only where the file was read and the host has
/// what the profile says, and then the row says how the way to Mimir
/// stands. Everything else has words of its own here, "not known" and
/// "cannot be read" among them (finding HT-M1).
pub fn short_said(standing: &HostStanding, part: PartStanding) -> Option<String> {
    match said(standing, part, true) {
        Said::On | Said::Off => None,
        Said::NotKnown => Some(t!("hooks.three_not_known").into_owned()),
        Said::CannotBeRead => Some(t!("hooks.three_cannot_be_read").into_owned()),
        Said::Differs(part) => short_word(part),
    }
}

/// The sentence of the row "Checking" where the host is known to stand
/// otherwise than the switch says: switched on and no entry there (nothing
/// is checked), or switched off and the entry still there (it runs at
/// every call, and Mimir answers it). `None` wherever the state the core
/// told stands as it is.
pub fn checking_override(checking: &HostChecking) -> Option<(&'static str, String)> {
    let standing = &checking.standing;
    let wanted = checking.state != CheckState::Off;
    // Not read, or not readable: nothing is "on" and nothing is "off".
    if let Some(not_known) = not_known_text(standing, wanted) {
        return Some(not_known);
    }
    match said(standing, standing.checking, wanted) {
        // The host has what the profile says: the row says how the way to
        // Mimir stands (on, not reached and why, off).
        Said::On | Said::Off => None,
        Said::NotKnown | Said::CannotBeRead => Some((
            FAILED_MARK,
            t!(
                "hooks.host_cannot_be_read",
                wish = if wanted {
                    t!("hooks.wish_on")
                } else {
                    t!("hooks.wish_off")
                }
            )
            .into_owned(),
        )),
        Said::Differs(PartStanding::WantedNotOnHost) => Some((
            FAILED_MARK,
            t!("hooks.host_checking_not_set_up").into_owned(),
        )),
        Said::Differs(PartStanding::OnHostNotWanted) => Some((
            FAILED_MARK,
            t!(
                "hooks.host_checking_off_but_there",
                mode = mode_word(standing.checking_mode)
            )
            .into_owned(),
        )),
        // An entry there that does not check as the profile says: the
        // sentence of the part, never "on".
        Said::Differs(_) => Some(part_text(Part::Checking, standing)),
    }
}

/// The sentence of the row "Hooks" of a host where the core answered about
/// it and the host is known to stand otherwise than "events arrive", or is
/// not known: `None` where the file was read and Mimir's reporting entries
/// stand there as the profile says, and then the row says how the way to
/// Mimir stands.
pub fn reporting_override(
    standing: &HostStanding,
    switched_on: bool,
) -> Option<(&'static str, String)> {
    if let Some(not_known) = not_known_text(standing, switched_on) {
        return Some(not_known);
    }
    match said(standing, standing.reporting, switched_on) {
        Said::On | Said::Off => None,
        _ => Some(part_text(Part::Reporting, standing)),
    }
}

/// Why a thing stays, in words.
pub fn stays_text(why: StaysWhy) -> String {
    let key = match why {
        StaysWhy::YoursBefore => "hooks.stays_yours_before",
        StaysWhy::NotKnownWhose => "hooks.stays_not_known_whose",
        StaysWhy::SomebodyListens => "hooks.stays_somebody_listens",
        StaysWhy::CannotAsk => "hooks.stays_cannot_ask",
        StaysWhy::NotMimirs => "hooks.stays_not_mimirs",
        StaysWhy::NotEmpty => "hooks.stays_not_empty",
        StaysWhy::Link => "hooks.stays_link",
        StaysWhy::DiffersFromFile => "hooks.stays_differs_from_file",
        StaysWhy::RunningWork => "hooks.stays_running_work",
        StaysWhy::GoesLater => "hooks.stays_goes_later",
    };
    t!(key).into_owned()
}

/// A thing of Mimir's on a host, in words. A name that came from the host
/// is data.
pub fn thing_text(row: &HostThingRow) -> String {
    let count = row.count;
    let name = as_data(row.name.as_deref().unwrap_or_default());
    match row.thing {
        HostThing::ReportingEntries => t!("hooks.thing_reporting", count = count).into_owned(),
        HostThing::CheckingEntries => t!("hooks.thing_checking", count = count).into_owned(),
        HostThing::RecordingEntries => t!("hooks.thing_recording", count = count).into_owned(),
        HostThing::DenyRules => t!("hooks.thing_deny", count = count).into_owned(),
        HostThing::Backup => t!("hooks.thing_backup").into_owned(),
        HostThing::RulesNote => t!("hooks.thing_rules_note").into_owned(),
        HostThing::TemporaryCopies => t!("hooks.thing_temporary", count = count).into_owned(),
        HostThing::ClaudeDirectory => t!("hooks.thing_claude").into_owned(),
        HostThing::OwnSocket => t!("hooks.thing_own_socket", name = name).into_owned(),
        HostThing::OtherSocket => t!("hooks.thing_other_socket", name = name).into_owned(),
        HostThing::ForeignInDirectory => t!("hooks.thing_foreign", count = count).into_owned(),
        HostThing::SocketDirectory => t!(
            "hooks.thing_directory",
            directory = mimir_core::remote_hooks::remote_directory()
        )
        .into_owned(),
        HostThing::Sessions => t!("hooks.thing_sessions", count = count).into_owned(),
        HostThing::Uploads => t!("hooks.thing_uploads", count = count).into_owned(),
    }
}

/// A row of the inventory: the thing and whether it goes or stays, and
/// why, with its mark (a tick for what goes, a dash for what stays).
pub fn inventory_line(row: &HostThingRow) -> (&'static str, String) {
    let thing = thing_text(row);
    match row.stays {
        None => (
            ON_MARK,
            t!("hooks.plan_thing_goes", thing = thing).into_owned(),
        ),
        Some(why) => (
            MISSING_MARK,
            t!(
                "hooks.plan_thing_stays",
                thing = thing,
                why = stays_text(why)
            )
            .into_owned(),
        ),
    }
}

/// The last sentence of the inventory: whether anything of Mimir's is left
/// on the host after the removal.
pub fn inventory_sum(inventory: &HostInventory) -> String {
    if inventory.leaves_something() {
        t!("hooks.plan_leaves_something").into_owned()
    } else {
        t!("hooks.plan_leaves_nothing").into_owned()
    }
}

/// The rules a plan leaves although they equal Mimir's, and why. The rules
/// are fixed words of Mimir's own list.
pub fn kept_rules_text(kept: &KeptRules) -> String {
    let count = kept.rules.len();
    let rules = kept
        .rules
        .iter()
        .map(|rule| as_data(rule))
        .collect::<Vec<_>>()
        .join(", ");
    match kept.why {
        KeptRulesWhy::YoursBefore => {
            t!("hooks.plan_kept_yours", count = count, rules = rules).into_owned()
        }
        KeptRulesWhy::NotKnown => {
            t!("hooks.plan_kept_not_known", count = count, rules = rules).into_owned()
        }
    }
}

/// The note about the checking hook in the rail, built from the hosts the
/// page shows (finding T5): what the hook does where it asks and where it
/// only bars, and what happens while Mimir is away on a personal and on an
/// autonomous host, each with the hosts it holds for. For a host whose
/// file Mimir read, the entry on the host says which; otherwise the
/// profile does, and the note says that it is the profile. The last
/// sentence says that the effect in Claude Code is built to its
/// documentation and has not been tried against a real one (finding S3).
pub fn check_note(hosts: &[HostView]) -> String {
    let (mut ask, mut only_bar) = (Vec::new(), Vec::new());
    let (mut personal, mut autonomous) = (Vec::new(), Vec::new());
    for host in hosts {
        let Some(checking) = &host.checking else {
            continue;
        };
        let standing = &checking.standing;
        let label = as_data(&host.label);
        let (mode, agents, name) = match (standing.checking_mode, standing.checking_agents) {
            (Some(mode), Some(agents)) => (mode, agents, label),
            _ if checking.state != CheckState::Off => (
                checking.mode,
                checking.agents,
                t!("hooks.note_check_says_profile", host = label).into_owned(),
            ),
            _ => continue,
        };
        match mode {
            HookMode::AskAtDangers => ask.push(name.clone()),
            HookMode::OnlyBar => only_bar.push(name.clone()),
        }
        match agents {
            HostAgents::Personal => personal.push(name),
            HostAgents::Autonomous => autonomous.push(name),
        }
    }
    let mut note = vec![t!("hooks.note_check").into_owned()];
    let none = ask.is_empty() && only_bar.is_empty();
    if none {
        note.push(t!("hooks.note_check_no_host").into_owned());
    }
    let mut say = |key: &str, hosts: &[String]| {
        if !hosts.is_empty() {
            note.push(t!(key, hosts = hosts.join(", ")).into_owned());
        }
    };
    say("hooks.note_check_ask", &ask);
    say("hooks.note_check_only_bar", &only_bar);
    say("hooks.note_check_personal", &personal);
    say("hooks.note_check_autonomous", &autonomous);
    note.push(t!("hooks.note_check_here").into_owned());
    note.push(t!("hooks.note_check_untried").into_owned());
    note.join(" ")
}

impl HooksPage {
    /// What stands on the host, part by part, as the core read it: one row
    /// that says whether it was read, one for each part, and one for what
    /// else is in the file. Only for a host the core said something about.
    pub(super) fn standing_blocks(
        &self,
        index: usize,
        host: &HostView,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
    ) {
        let Some(checking) = &host.checking else {
            return;
        };
        let standing = &checking.standing;
        let name = move |part: &str| format!("hooks-host-{index}-stands-{part}");
        let (mark, text) = read_text(standing, host.hooks.connected);
        let selector = name("read");
        stops.push(
            blocks,
            false,
            value_row(
                t!("hooks.stands_read_title").into_owned(),
                marked(mark, text).debug_selector(move || selector),
            ),
        );
        if standing.read != HostFileRead::Read {
            return;
        }
        for part in Part::ALL {
            let (mark, text) = part_text(part, standing);
            let selector = name(part.word());
            stops.push(
                blocks,
                false,
                value_row(
                    part.title(),
                    marked(mark, text).debug_selector(move || selector),
                ),
            );
        }
        let mut also = Vec::new();
        if standing.other_version > 0 {
            also.push(
                t!("hooks.stands_other_version", count = standing.other_version).into_owned(),
            );
        }
        if standing.foreign > 0 {
            also.push(t!("hooks.stands_foreign", count = standing.foreign).into_owned());
        }
        if !also.is_empty() {
            let selector = name("also");
            let mark = if standing.other_version > 0 {
                FAILED_MARK
            } else {
                KEPT_MARK
            };
            stops.push(
                blocks,
                false,
                value_row(
                    t!("hooks.stands_also").into_owned(),
                    marked(mark, also.join(" ")).debug_selector(move || selector),
                ),
            );
        }
    }

    /// The whole member `hooks` of the settings file of the host as it was
    /// read, the host's own hooks among them: data, line by line.
    pub(super) fn member_blocks(
        &self,
        index: usize,
        host: &HostView,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
    ) {
        let Some(file) = &host.file else {
            return;
        };
        let lines = match &file.hooks {
            Some(text) => json_lines(text),
            None => vec![t!("hooks.host_plan_none").into_owned()],
        };
        let more = lines.len().saturating_sub(MEMBER_LINES);
        let selector = format!("hooks-host-{index}-member");
        let mut shown = div()
            .debug_selector(move || selector)
            .flex()
            .flex_col()
            .children(
                lines
                    .into_iter()
                    .take(MEMBER_LINES)
                    .map(|line| div().child(line)),
            );
        if more > 0 {
            shown =
                shown.child(div().child(t!("hooks.host_member_more", count = more).into_owned()));
        }
        stops.push(
            blocks,
            false,
            value_row(t!("hooks.host_member").into_owned(), shown),
        );
        let selector = format!("hooks-host-{index}-member-note");
        stops.push(
            blocks,
            false,
            prose_row(t!("hooks.host_member_note").into_owned()).debug_selector(move || selector),
        );
    }
}

/// The rows of a plan that say which rules stay, and for a removal what of
/// Mimir's on the host goes and what stays: in words, under the JSON.
pub(super) fn plan_rows(index: usize, plan: &HostHooksPlan) -> Vec<Div> {
    let name = move |part: &str| format!("hooks-host-{index}-{part}");
    let mut rows = Vec::new();
    if let Some(kept) = &plan.kept_rules {
        let selector = name("plan-kept-rules");
        rows.push(value_row(
            t!("hooks.plan_kept_rules").into_owned(),
            marked(MISSING_MARK, kept_rules_text(kept)).debug_selector(move || selector),
        ));
    }
    if plan.change != mimir_proto::HostHooksChange::Remove {
        return rows;
    }
    let selector = name("plan-inventory");
    let list = match &plan.inventory {
        None => div().debug_selector(move || selector).child(marked(
            FAILED_MARK,
            t!("hooks.plan_inventory_unread").into_owned(),
        )),
        Some(inventory) => {
            let mut list = div()
                .debug_selector(move || selector)
                .flex()
                .flex_col()
                .children(inventory.rows.iter().map(|row| {
                    let (mark, text) = inventory_line(row);
                    marked(mark, text)
                }));
            if inventory.more {
                list = list.child(marked(
                    MISSING_MARK,
                    t!("hooks.plan_inventory_more").into_owned(),
                ));
            }
            list.child(div().child(inventory_sum(inventory)))
        }
    };
    rows.push(value_row(t!("hooks.plan_inventory").into_owned(), list));
    rows
}
