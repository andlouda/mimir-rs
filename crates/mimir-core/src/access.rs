//! The gate of the control interface.
//!
//! Every call a client makes through Mimir's control interface passes here,
//! whatever the client is: the MCP adapter, the built-in AI, later the voice
//! control. The gate decides, never the client and never the model behind
//! it. It fails closed: what it cannot check or cannot record is refused.
//!
//! # The way of a call
//!
//! 0. A call over the socket: the client on its connection was removed, or
//!    does not count any more: refused (`RefusalCode::Key`). The highest
//!    level the user gave the client is lower than the call needs: refused
//!    (`RefusalCode::Level`; see "Who a client is" below). Looked at after
//!    steps 1 and 2, and again wherever they are.
//! 1. Access is switched off: refused (`RefusalCode::Disabled`).
//! 2. The level of the tool is switched off: refused (`RefusalCode::Level`,
//!    and the answer names the level the call needs).
//! 3. The profile the tool names is a server (`docs/SPEC.md`, "Wofür ein
//!    Profil ist"), as its stored entry says, or its entry cannot be read:
//!    refused (`RefusalCode::Barred`, [`SERVER_PROFILE`]). The pane the
//!    tool names is isolated or is not there: refused
//!    (`RefusalCode::UnknownPane`), the same answer for both. The pane has
//!    a lower highest level than the call needs: refused
//!    (`RefusalCode::Level`, see "The highest level of a pane" below).
//! 4. The call is wrong in itself: refused (`RefusalCode::Invalid`).
//! 5. The audit entry `AuditOutcome::Allowed` is written. If it cannot be
//!    written the call is refused (`RefusalCode::Busy`): no tool without
//!    its entry.
//! 6. A call of `Level::Run` is confirmed by the user in Mimir's window,
//!    and so is text or a key of level 3 where its pane is not proven to
//!    wait for it (see "Text and keys of level 3" below),
//!    within `CONFIRM_PATIENCE` from the moment the window shows the
//!    question ([`Shown`]), which it has to do within `QUEUE_PATIENCE`;
//!    otherwise refused
//!    (`RefusalCode::NotConfirmed`, for a no and for no answer alike: a
//!    client does not learn whether the user is there). After a yes, steps
//!    1 to 3 are checked again: the question stood for a while.
//! 7. The tool is carried out by the `Executor`. An answer that does not
//!    fit the tool is not passed on, and neither is the content of a pane
//!    that was isolated while it was read, nor which agent runs in it, nor
//!    that its agent waits (`Tool::ReadInbox`). What the window says it
//!    changed (`Carried::Changed`) is passed on in `ServerMessage::Done`
//!    only if it belongs to the call (`Change::belongs_to`).
//! 8. A second audit entry says what became of the call, whatever becomes
//!    of the client: from step 5 on it is written when the last hand lets
//!    go of the call ([`OpenCall`]). A client that leaves before the tool
//!    went to the `Executor` leaves nothing carried out
//!    (`AuditOutcome::ClientLeft`, or not confirmed while its question
//!    stands). One that leaves afterwards does not call the tool back: the
//!    answer is waited for without the client ([`Carrying`]), and the log
//!    says what it says. Only where no answer comes any more
//!    ([`LEFT_PATIENCE`], or Mimir ends) it says `AuditOutcome::Unknown`:
//!    never a guess.
//!
//! Between steps 4 and 5 a call that opens an address, waits, opens a pane
//! or asks again what was just refused may be refused for its rate
//! (`RefusalCode::RateLimited`; see "Limits" below), and a command or text
//! for what it names (`RefusalCode::Barred`). `RefusalCode::Busy` is left
//! for what failed: the audit log, the window, a host.
//!
//! # Permissions that stay
//!
//! A call of level 4 is confirmed by the user. The question has up to four
//! answers ([`Verdict`]): once, for this pane (this tool in this pane for
//! the client that asked, in memory only, until the pane is closed or
//! isolated, the client's connection or the gate ends), always (a
//! stored [`Rule`] for this tool in every pane that is not isolated) and
//! no. A key of `send_key` that triggers something is allowed for a pane by
//! itself, never with another key, and never always. A permission is kept
//! only after the checks that follow the answer, and not at all if the pane
//! was isolated while the question stood ([`Gate::keep`]). Which are
//! offered ([`Offer`]) is decided in one place, [`offer_for`], next to the levels: a tool that reaches another machine
//! (`connect_profile`, `open_host_session`, `end_host_session`) offers
//! once and no, and no rule or pane permission ever applies to it, whatever
//! a file says. So do `name_pane` and `rename_folder`: a name decides which
//! pane or folder the user takes for which, and the owner wants each one
//! confirmed ([`asks_every_time`]). The order of the gate: level; isolated pane (no rule
//! reaches one); a rule or a pane permission that covers the call lets it
//! through without a question, and the audit entry says by which; else the
//! user is asked. No answer is no. Rules are entries in the store
//! ([`RULE_KIND`]); no tool reads, adds or removes a rule or a permission.
//!
//! # Commands
//!
//! `Tool::RunCommand` writes a command and Enter in one step, so the gate
//! knows what runs and judges it ([`crate::command`]) between steps 4 and
//! 5: a command that names SSH files is refused (`RefusalCode::Barred`)
//! before anybody is asked; then the shell of the pane has to wait at its
//! prompt, as far as the host can tell ([`Executor::shell_waits`]), or the
//! call is refused. A dangerous command (`rm`, one that reaches another
//! machine, a pattern) is asked with a warning, once or no; a compound one
//! is asked once or no; a simple one may be covered by a permission for
//! the pane or a rule for commands that begin with the same words, else
//! it is asked with those answers too. `write_text` is refused for text
//! that names SSH files, and text with keys in it carries the warning of
//! its dangers. The question before `send_enter` shows the line at the
//! cursor as the screen shows it ([`Executor::cursor_line`]), and that
//! line is judged the same way; so does the question before text with
//! keys in it. No rule ever covers Enter, and neither does auto mode of a
//! pane: the row on the screen is not what the shell keeps as its line.
//! After the user's yes the gate looks once more
//! ([`Gate::still_as_asked`]): the line has to be the one
//! that was shown, and the shell of a command has to wait still, or
//! nothing is sent.
//!
//! # Text and keys of level 3
//!
//! `write_text` of level 3 (plain text) and `send_key` of level 3 (a key
//! that moves or edits) are asked once or no, every time, unless the gate
//! can prove that the pane waits for them (`docs/SPEC.md`, "Stufe 3 fragt,
//! wo das Pane nicht nachweislich Text erwartet"; owner's decision D5): a
//! single character can answer the question of a program that reads single
//! keys, such as the permission dialog of another agent. The one proof is
//! that the shell of the pane waits at its prompt
//! ([`Executor::shell_waits`]: the shell alone in the foreground group of
//! its terminal, which is in the state of a line editor). Text then goes in
//! as pasted text and in no other way ([`Executor::write_as_paste`]), so
//! the shell has to take that ([`Executor::bracketed_paste`]) on the main
//! screen ([`Executor::alternate_screen`]) with no agent found in the pane.
//! A key goes in only if it is on the list of those that move or edit
//! (`NamedKey::is_inert_at_a_prompt`): Tab always asks. What cannot be told
//! is not proven. The audit entry of a call let through so names why
//! ([`SHELL_PROMPT`]). No rule, permission or mode covers the question.
//!
//! # Simple commands without a question, per pane
//!
//! The user may let simple commands (judged so: not refused, no danger,
//! not compound) run without a question in a pane
//! ([`Gate::set_simple_commands`]; `docs/SPEC.md`, "Einfache Befehle ohne
//! Frage, je Pane"). Only the window sets it, as the user; no tool and no
//! answer to a question does. It is kept as an entry of its own
//! ([`SWITCH_KIND`]) for the tmux session of the pane, as long as both the
//! pane and that session exist (owner's decision D7): the entry names the
//! session by its profile, its name and when tmux made it
//! ([`PaneSession`]), and counts for no other session. It grants a right,
//! so it counts only with its seal, and while the vault is locked no
//! switch holds. A pane whose session is not known has it in memory only,
//! for this run. A pane on an SSH host takes it only while the
//! developer mode with its switch SSH is on, and loses it when either goes
//! off; every pane loses it when it is isolated or closed. It changes
//! nothing else: dangers ask, compound commands ask, SSH files are refused,
//! a command that reaches another machine follows the developer mode, and
//! Enter, keys and names ask every time. A call let through by it carries
//! [`PANE_SIMPLE`] in its entries, after a rule or a permission for the
//! pane that covers it as well; switching it is logged as the user's
//! ([`SIMPLE_ON`], [`SIMPLE_OFF`]).
//!
//! # Sets of approvals
//!
//! The user may bundle rules for commands under a name and switch the bundle
//! on for a pane (`docs/SPEC.md`, "Freigabe-Sets"; `access/sets.rs`). A set is
//! asked last, after rules, permissions and before the switch of the pane, and
//! only for a command a rule may cover at all; the entry in the log names the
//! set and the rule. It counts only with its seal, and so does the choice
//! for the pane. Only the window makes, changes and switches sets.
//! `list_pane_rights` tells the names of those that are on and how many rules
//! each has, never a rule.
//!
//! # The highest level of a pane
//!
//! The user may give a pane a highest level of its own (owner's decision D7
//! of 23 December 2026; `docs/SPEC.md`, "Höchste Stufe je Pane"):
//! [`Gate::set_pane_level`]. The switches of the levels stay the upper
//! bound; a level of a pane only takes away, and without one the pane has
//! what the switches say. It is checked in step 3, after the pane was found
//! to be there and not isolated, and so again after the user's answer; a
//! call above it is refused with `RefusalCode::Level`. It holds for every
//! pane a tool names and for the pane of a session `end_host_session` names
//! ([`Gate::within_pane_levels`]).
//!
//! It is an entry of its own ([`PANE_LEVEL_KIND`]) for the session the pane
//! shows, by its host and its name. Because it only takes rights away it is
//! read like the user's patterns: a stored level counts whoever wrote it,
//! with or without its seal; one whose seal stands counts although its
//! entry is gone, broken or higher now; the lowest of all holds. What
//! cannot be read counts as level 1. Raising it needs the open vault where
//! there is one; lowering never waits. Only the window sets it; clients
//! read it with `list_pane_rights`.
//!
//! # Tools that open an address
//!
//! `Tool::OpenReference` and `Tool::OpenLink` (level 2) hand an address to
//! the browser of the user, which is logged in; an address can carry data
//! out. So, between steps 4 and 5:
//!
//! - at most [`MAX_OPENED_PER_MINUTE`] calls a minute for each client
//!   (and [`MAX_OPENED_ALL_CLIENTS_PER_MINUTE`] for all together, so that
//!   a client that renames itself gains nothing); the next is refused
//!   (`RefusalCode::RateLimited`);
//! - a reference is made by the gate from the Git remote of the directory
//!   of the pane, which the executor asks the host for
//!   ([`Executor::remotes`]); the client names no address. A link has to
//!   pass `mimir_term::links::is_web_link`, else it is refused before
//!   anybody is asked;
//! - every address, the one a client wrote and the one the gate made of a
//!   reference alike, is confirmed by the user (once, always for this
//!   host, or no) unless a rule allows its host ([`Gate::opening_of`], the
//!   one place that decides it). That a pane has a remote on the host is
//!   not enough, and neither is that the gate made the address: the remote
//!   is a file the program in the pane can write, so its host is as much a
//!   client's choice as an address it spells out (finding M1 of the audit
//!   of 24 December 2026);
//! - the audit entries of the call say where the address leads, and nothing
//!   of what it carries ([`LoggedAddress`]).
//!
//! The executor is only ever handed `Tool::OpenLink`, with an address that
//! passed all of this.
//!
//! # Isolated panes
//!
//! A client learns that isolated panes exist, from the count in the answer
//! to `Tool::ListPanes`, and never which. An isolated pane is therefore
//! refused exactly as a pane that does not exist: in the same step, with
//! the same code and the same message, and before anything else about the
//! call is looked at or the user is asked. That is why step 3 asks the
//! executor which panes there are instead of leaving a missing pane to step
//! 7; otherwise a call that is wrong in itself, or one the user has to
//! confirm, would tell the two apart. `RefusalCode::Isolated` is never
//! sent.
//!
//! # Folders
//!
//! The folders of the sidebar only sort panes. `list_folders` (level 1)
//! tells each folder with the panes in it that are not isolated: the gate
//! leaves isolated ones out once more after the window has answered, as
//! for the list of panes. `move_to_folder` names a pane and is refused for
//! an isolated one like for one that is not there. A folder is named by
//! its id (32 characters of 0-9 and a-f); a name is cleaned like the name
//! of a pane. No folder tool closes or ends a pane, and the audit entries
//! name the tool and the pane, never a folder or its name.
//!
//! # The state of agents
//!
//! `list_panes` tells for each pane the agent in it and what it does
//! (`AgentStatus`), and `read_inbox` who waits. Both follow one rule,
//! [`told_agents`]: a state from the hooks of an agent on this machine is
//! proven for its pane and told; every other state is told as unknown, to
//! every client and whether there are isolated panes or not, so that no
//! difference between two answers tells where an isolated agent works.
//! The window applies it; the gate leaves isolated panes out once more and
//! keeps a folder only in the form of an id.
//!
//! # Waiting for an agent
//!
//! `wait_for` (level 1) waits in the gate until the state of the agent in
//! a pane, as [`told_agents`] tells it, changes or reaches the one named,
//! or until its time is up (at most [`MAX_WAIT_MS`]). The window pushes
//! the agents whenever they change ([`Gate::set_agents`]); that, an
//! isolation, a closed pane and a change of the settings wake every wait
//! (a `tokio::sync::watch`). Nothing polls and nothing sleeps but the one
//! timer of the time limit. A pane that is isolated or closed while it is
//! waited on ends the wait with the answer for a pane that does not exist.
//! At most [`MAX_WAITS_PER_CLIENT`] waits for each client and
//! [`MAX_WAITS_ALL_CLIENTS`] for all together (else
//! `RefusalCode::RateLimited`); the place of a wait is freed when its
//! future is dropped, also when the client goes.
//!
//! # Port forwards
//!
//! `list_forwards` (level 1) tells the forwards of the profiles that stand
//! now and nothing else; the gate passes on only a list whose every entry
//! has the form of one (an id, ports and a host as [`forward_problem`]
//! takes them). `add_forward` (level 4) reaches another machine: asked
//! every time, once or no, and no rule, permission or mode covers it. Its
//! ports and host are checked in step 4 by the one rule of
//! `mimir_proto::forward_problem`; there is no address to listen on but
//! 127.0.0.1. `remove_forward` (level 2) only closes a port here. The
//! audit entries of both name the profile and the ports, never the host.
//!
//! # Sessions on this machine
//!
//! `list_host_sessions`, `open_host_session` and `end_host_session` take
//! [`THIS_MACHINE`] in the place of a profile for the sessions on Mimir's
//! own tmux server here. The same levels, the same question every time
//! with once and no, and no developer mode lets one through: it is no SSH.
//! A name is held to the form Mimir gives such sessions before anybody is
//! asked. Which session belonged to an isolated pane only the window
//! knows; it answers for such a session as for one that is not there.
//!
//! # Earlier sessions of an agent
//!
//! `list_agent_sessions` (level 1) and `resume_agent_session` (level 4)
//! are held back: every call of either is refused with one fixed sentence
//! after access, level and server profile, and nobody is asked anything
//! for them. The one guard and the reason are in `past_sessions`.
//!
//! # Arranging the window
//!
//! `show_sidebar`, `hide_sidebar`, `show_page`, `fold_group`,
//! `resize_split`, `set_width` and `move_pane` (level 2) arrange the
//! window as the pointer and the keys do. They ask nobody. Every pane they
//! name is refused in step 3 if it is isolated or not there, the second
//! pane of `move_pane` ([`Tool::second_pane`]) as the first. A group of the
//! sidebar is named by a folder's id, a host or a pane; the window refuses
//! a group that only isolated panes make, as one that is not there. The log
//! names the tool and the first pane, never a host, a folder or a page.
//!
//! # What a client may do now
//!
//! `current_access` (level 1) tells the levels switched on now and, for
//! each tool in its plain form ([`Tool::plain`]), its level, whether it is
//! allowed now and whether Mimir may ask the user first
//! ([`Tool::may_ask`]). It names no pane but those that let simple
//! commands run unasked, and neither permissions, rules nor the developer
//! mode: no tool reads those.
//!
//! `list_pane_rights` (level 1) tells for each pane a client may see
//! whether simple commands run unasked there, the highest level of its own
//! where it has a lower one, and how many permissions the user gave for it,
//! never which. The panes that are kept from clients
//! (isolated, held back by a seal, on a server) are only counted, together,
//! as in the answer to `list_panes`.
//!
//! # Seals
//!
//! Where there is a vault, what grants rights counts only with its seal
//! ([`crate::seal`]; `docs/SPEC.md`, "Siegel über Einträge, die Rechte
//! geben oder etwas verbergen"): a rule without one allows nothing, the
//! developer mode without one is off, a profile without one is a server,
//! and a pane brought back from a remembered session without one is kept
//! from clients like an isolated one ([`Gate::hold_pane`]). While the
//! vault is locked nothing counts as sealed, and the window gives no right
//! ([`Gate::rights_wait_for_vault`]); opening it releases what its seals
//! vouch for at once, because every check reads them anew. Taking a right
//! away works whatever the vault says, and is whole at the click
//! ([`Gate::begin`], `at_click`). Without a vault an entry that gives a
//! right counts once the user wrote or confirmed it ([`crate::seal`]). The
//! user's own patterns always hold; their removal holds only when the user
//! removed them in the window with the vault open, and where that cannot
//! be said every command asks ([`PatternReading::doubtful`]). The gate
//! seals what the user does in the window ([`Gate::add_rule`], the answer
//! "always", [`Gate::set_developer`], [`Gate::add_own_pattern`],
//! [`Gate::remove_own_pattern`]) and what the user confirms on the page
//! "AI" ([`Gate::confirm`]); no tool seals or confirms, and none ever may.
//!
//! # Limits
//!
//! For every client on a connection ([`Service::call_from`];
//! `docs/SPEC.md`, "Grenzen je Client"): so many calls at once and then so
//! many a second ([`CALLS_OF_A_CLIENT`], [`CALLS_OF_ALL_CLIENTS`]), looked
//! at before anything else, with one entry a minute in the log for the
//! refused ones; so many panes it opened that are open still
//! ([`MAX_PANES_PER_CLIENT`], [`MAX_PANES_ALL_CLIENTS`]) and so many opened
//! in a while ([`PANES_OPENED`]); and a question the user refused or did not
//! answer is not put again for [`REFUSED_REST_MS`], whoever asks it. Hellos
//! are held to [`HELLOS`].
//!
//! # Who a client is
//!
//! Over the socket nobody gets in without the key of a client the user made
//! ([`Service::hello_from`], `clients`; `docs/SPEC.md`, "Schlüssel je
//! KI-Client"). Such a client is called what the user called it, whatever it
//! says of itself, and has at most the level the user gave it. The gate
//! takes no client for a part of Mimir: the roles of those are refused and
//! their names are not kept ([`Role::is_for_clients`], `clean_name`). What a
//! client may do beyond one call hangs on its connection and not on its
//! name.
//!
//! # What is kept out of logs
//!
//! The audit entries hold fixed words, numbers and the cleaned name of the
//! client. The messages of refusals are fixed sentences. Neither repeats
//! the text of a call, the content of a pane or where an agent works, and
//! neither do the `Debug` forms of [`Confirmation`] and [`Carried`].

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::future::Future;
use std::hash::{BuildHasher, RandomState};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mimir_proto::control::{
    AgentInfo, AgentStatus, Change, FolderInfo, Level, Levels, PaneInfo, PaneRights, ProfileInfo,
    ReadWhat, RecordInfo, RefusalCode, ServerMessage, Tool, ToolAccess, WaitUntil, WaitingInfo,
    MAX_AGENT_DIRECTORY, MAX_PART_WIDTH, MAX_READ_LINES, MAX_RECORD_ENTRIES, MAX_RESIZE_PERCENT,
    MAX_WAIT_MS, PROTOCOL, TEXT_SIZES, THIS_MACHINE,
};
use mimir_proto::hidden::is_hidden;
use mimir_proto::{
    forward_problem, AgentState, InFront, PaneAgent, PortForward, FORWARD_DEFAULT_HOST,
};
use mimir_term::links::is_web_link;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tokio::time::{sleep_until, timeout, Instant};

use crate::audit::{is_profile_id, AuditEntry, AuditOutcome, AuditSink, LoggedAddress};
use crate::bar_sets::{BAR_KIND, LOCAL_MODE_KIND};
use crate::command::{self, Danger};
use crate::forge;
use crate::host_sessions;
use crate::limits::MachineItem;
use crate::pace::{Limit, Pace};
use crate::pane_name;
use crate::presets::PRESET_KIND;
use crate::profiles::ForClients;
use crate::seal::beside::clients::ClientsBeside;
use crate::seal::beside::later_no::LaterNo;
use crate::seal::{self, Reading, SealState, Seals, Verified};
use crate::sets::{PANE_SETS_KIND, SET_KIND};
use crate::store::Store;
use crate::talk_permit::TalkPermit;

mod answer_way;
mod apply_preset;
mod at_click;
mod auto_mode;
mod bars;
mod carried_debug;
mod clients;
mod drafts;
mod elsewhere;
mod held;
mod held_up;
mod hops;
mod kept_limits;
mod level_since;
mod levels;
mod limits;
mod local_mode;
mod lowered;
mod machine;
mod named_list;
mod new_names;
mod once;
mod open_call;
mod openings;
mod own_forwards;
mod past_sessions;
mod place;
mod presets;
mod restrictions;
mod sets;
mod standing;
mod standing_line;
mod taken_over;
mod unticketed;
mod why_void;
mod widening;
mod yes;

pub use answer_way::{AnswerWay, How};
pub use apply_preset::{
    AskedAbout, CoreSide, NarrowingBegun, NotNarrowed, PresetNarrowed, PresetNext, PresetOpened,
    PresetShown, PRESET_APPLIED, PRESET_ENDED, PRESET_OPENED, PRESET_PARTLY, PRESET_TAKEN_BACK,
};
pub use at_click::Clicked;
use at_click::{Click, Seen};
pub(crate) use auto_mode::hooks_may_leave_out;
pub use auto_mode::OWED_KIND as OPEN_SWITCH_OWED_KIND;
pub use auto_mode::{is_talk, read_talk_mark, TalkMark, BY_OPEN, OPEN_OFF, OPEN_ON, PANE_TALKING};
pub use auto_mode::{
    names_from_pane, use_gate_for_hooks, AutoEnd, ANSWERED_BEFORE, ANSWER_LASTS, AUTO_ENDS,
    AUTO_INHERITED, AUTO_NEEDS_BOX, AUTO_OFF, AUTO_ON, FROM_PANE, MOST_ASKED,
    MOST_ASKED_OF_A_CLIENT, PANE_AUTO, QUESTION_ALLOWED, QUESTION_REFUSED,
};
pub use bars::{BarStanding, ListedBar, BAR_REMOVED, BAR_SAVED};
pub use clients::{
    usable_client_name, ClientNotMade, Knock, ListedClient, MadeClient, Peer, CLIENT_HELLOS,
    CLIENT_LEVEL, CLIENT_MADE, CLIENT_PINNED, CLIENT_REMOVED, CLIENT_UNPINNED, REFUSED_HELLOS,
};
pub use held_up::{YES_HELD_UP, YES_NOT_TAKEN_BACK};
pub use kept_limits::{KeptLimit, LIMITS_LIFTED};
pub use level_since::LevelSince;
use levels::{LevelValue, SessionPlace};
pub(crate) use limits::{sealed_levels, sealed_limits};
pub use local_mode::{LocalHookMode, LOCAL_ASKS, LOCAL_ONLY_BAR};
pub use lowered::SEALS_SETTLED;
pub use machine::{MACHINE_LEVEL_OFF, STANDING_HELD};
pub(crate) use named_list::stands_as_named;
pub use named_list::{ListInForce, NamedList};
pub use new_names::names_at_creation;
use new_names::with_clean_name;
pub use once::{OnceWhy, OnlyOnce};
use open_call::{Carrying, OpenCall};
pub use open_call::{MAX_LEFT_ALL_CLIENTS, MAX_LEFT_KEPT, MAX_LEFT_PER_CLIENT};
use openings::is_open_host;
pub use presets::{
    ListedPreset, NotSaved, OwnStanding, PRESET_CONFIRMED, PRESET_REMOVED, PRESET_SAVED,
};
pub use restrictions::{KeptBars, Restrictions, TakenOnMachine};
pub use sets::{
    ListedSet, PaneSets, SetOffered, SET_CONFIRMED, SET_IMPORTED, SET_OFF, SET_ON, SET_REMOVED,
    SET_SAVED,
};
pub use standing::{Approval, StandingList};
pub use taken_over::{TakenOver, SEALS_CONFIRMED_TOGETHER};
pub use why_void::{LevelsWait, Void, VoidReason};
pub use widening::{Ticket, Widening, WideningRefused, WIDENING_PATIENCE_MS, WIDENING_REST_MS};
use yes::Yes;

/// The most bytes the text of a `Tool::WriteText` may have.
pub const MAX_TEXT: usize = 64 << 10;

/// How long the user gets to answer the question before a call of
/// `Level::Run`. No answer in that time is a no.
pub const CONFIRM_PATIENCE: Duration = Duration::from_secs(120);

/// How long a question may wait to be shown at all: behind another
/// question in the window, or in a window that is not the active one. A
/// whole question before it fits, and some more.
pub const QUEUE_PATIENCE: Duration = Duration::from_secs(150);

/// How long the answer to a tool that is being carried out is waited for
/// after its client has left: longer than the window takes for any tool
/// (30 seconds), and not for ever.
pub const LEFT_PATIENCE: Duration = Duration::from_secs(60);

/// Tells the gate that a question stands before the user now: from that
/// moment on the user's time to answer runs, and it is
/// [`Shown::patience`] long. The window calls [`Shown::now`] when the
/// question comes to the front of its bar while the user can see it.
pub struct Shown {
    signal: Option<tokio::sync::oneshot::Sender<()>>,
    patience: Duration,
    /// Where the window says how the answer came (`answer_way`).
    how: How,
}

impl Shown {
    /// A signal for a question the user then has `patience` to answer, and
    /// where the gate learns that it is shown.
    pub fn new(patience: Duration) -> (Self, tokio::sync::oneshot::Receiver<()>) {
        let (signal, seen) = tokio::sync::oneshot::channel();
        (
            Self {
                signal: Some(signal),
                patience,
                how: How::default(),
            },
            seen,
        )
    }

    /// The question is shown. Only the first call counts.
    pub fn now(&mut self) {
        if let Some(signal) = self.signal.take() {
            let _ = signal.send(());
        }
    }

    /// How long the user has to answer once the question is shown.
    pub fn patience(&self) -> Duration {
        self.patience
    }
}

impl Default for Shown {
    /// A signal nobody listens to, with the usual time to answer.
    fn default() -> Self {
        Self {
            signal: None,
            patience: CONFIRM_PATIENCE,
            how: How::default(),
        }
    }
}

impl fmt::Debug for Shown {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Shown")
            .field("told", &self.signal.is_none())
            .field("patience", &self.patience)
            .finish()
    }
}

/// The most addresses one client has opened (or tried to) in a minute.
pub const MAX_OPENED_PER_MINUTE: usize = 5;
/// The most addresses all clients together have opened in a minute. A
/// client that gives itself a new name for every connection is held by
/// this.
pub const MAX_OPENED_ALL_CLIENTS_PER_MINUTE: usize = 15;
/// How long the gate counts opened addresses back.
const OPEN_WINDOW_MS: u64 = 60_000;
/// The most waits (`wait_for`) one client has at once.
pub const MAX_WAITS_PER_CLIENT: usize = 2;
/// The most waits all clients together have at once. A client that gives
/// itself a new name for every connection is held by this.
pub const MAX_WAITS_ALL_CLIENTS: usize = 8;
/// How many closed panes the gate remembers, for a wait that begins just
/// as its pane is closed. Pane numbers are not used again.
const CLOSED_KEPT: usize = 256;
/// How long the executor gets to ask the hosts for the remotes of panes.
pub const REMOTES_PATIENCE: Duration = Duration::from_secs(10);
/// What the audit entry says of a call that a permission for the pane let
/// through. A rule is named by its id.
pub const PANE_PERMISSION: &str = "pane";
/// The kind of the entries that hold the approval rules in the store.
pub const RULE_KIND: &str = "approval_rule";
/// The kind of the entries that hold the user's own dangerous patterns.
pub const DANGER_KIND: &str = "danger_pattern";
/// The kind of the entry that keeps the developer mode in the store.
pub const DEVELOPER_KIND: &str = "developer_mode";
/// The kind of the entries that keep the switch "simple commands without a
/// question" of a pane, one for each tmux session that has it on.
pub const SWITCH_KIND: &str = "pane_switch";
/// The kind of the entries that keep the highest level of a pane, one for
/// each session whose pane has a level of its own.
pub const PANE_LEVEL_KIND: &str = seal::LEVEL_KIND;
/// What the audit entry says of a call that the developer mode with its
/// switch SSH let through.
pub const DEVELOPER_SSH: &str = "developer_ssh";
/// What the audit entry says of a simple command that ran without a
/// question because the user lets simple commands run unasked in its pane.
pub const PANE_SIMPLE: &str = "pane_simple";
/// What the audit log calls the user switching that on and off in a pane
/// (`crate::audit::PANE_ACTIONS`).
pub const SIMPLE_ON: &str = "simple_commands_on";
pub const SIMPLE_OFF: &str = "simple_commands_off";
/// The role of the entries the window writes when the user switches the
/// developer mode, and the name it writes for itself.
pub const USER_ROLE: &str = "user";
pub const WINDOW: &str = "window";
/// The most characters of the line at the cursor a question shows: far
/// more than any line somebody types, so that the user sees all of what
/// Enter would run. Only a longer line is shown with a gap that says how
/// much is left out.
pub const MAX_SHOWN_LINE: usize = 16 << 10;

/// The calls one client may make ([`Service::call_from`]): so many at once,
/// then two a second. Every call writes into the audit log; a client in a
/// loop must not push older entries out of it.
pub const CALLS_OF_A_CLIENT: Limit = Limit {
    at_once: 120,
    every_ms: 500,
};
/// The calls all clients together may make. A client that gives itself a
/// new name for every connection is held by this.
pub const CALLS_OF_ALL_CLIENTS: Limit = Limit {
    at_once: 240,
    every_ms: 250,
};
/// The hellos all clients together may say: each writes into the log too.
pub const HELLOS: Limit = Limit {
    at_once: 60,
    every_ms: 1_000,
};
/// The panes all clients together may open in a while. Without it a client
/// could detach each pane and open the next, without an end.
pub const PANES_OPENED: Limit = Limit {
    at_once: 16,
    every_ms: 10_000,
};
/// The most panes that one client opened and that are open still.
pub const MAX_PANES_PER_CLIENT: usize = 8;
/// The most panes that clients opened, all together, and that are open.
pub const MAX_PANES_ALL_CLIENTS: usize = 16;
/// For how long a question the user refused, or did not answer, is not put
/// again, whoever asks it.
pub const REFUSED_REST_MS: u64 = 30_000;
/// How many refused questions the gate remembers.
const REFUSED_KEPT: usize = 256;
/// A client over its limit gets one entry in the log in this time.
const LIMITED_NOTED_MS: u64 = 60_000;

/// The most characters that are kept of the name a client gives itself.
const MAX_NAME: usize = 64;

/// The most characters that are kept of a message of the executor.
const MAX_MESSAGE: usize = 200;

/// The name of a client that gave none that could be kept.
const UNNAMED: &str = "unnamed";

/// What the log says about the role of a client that named none of the
/// four. The role it did name is its own text and is not written down.
const UNKNOWN_ROLE: &str = "unknown";

/// What the log calls the first message of a client.
const HELLO: &str = "hello";

const DISABLED: &str = "Access for clients is switched off.";
/// What the audit entry says of text or a key of level 3 that went in
/// without a question because the shell of the pane waits at its prompt.
pub const SHELL_PROMPT: &str = "shell_prompt";
/// What audit entries until 23 December 2026 say of text of level 3 that
/// went in without a question only because the program in the pane asked for
/// pasted text to be marked. Nothing is let through for that any more; the
/// page "Log" still reads the old entries.
pub const BRACKETED_PASTE: &str = "bracketed_paste";

/// For an isolated pane and for a pane that does not exist alike.
const UNKNOWN_PANE: &str = "There is no such pane.";
/// For a call above the highest level of a pane it touches.
const PANE_LEVEL_LOW: &str = "The user lets AI clients use this pane only up to a lower level \
     than this call needs; list_pane_rights says which, and only the user can change it.";
/// For text that may go in only as pasted text where the window cannot
/// paste it so.
const NO_PASTE: &str = "Mimir could not write the text as pasted text, so it wrote nothing.";
/// What a client is told where nothing can hand text to an agent.
const NO_TALK: &str = "Mimir could not hand this to the agent in the pane, so it sent nothing.";
const NOT_CONFIRMED: &str = "The user did not confirm the action.";
const ENTER_NOT_CONFIRMED: &str = "The user did not confirm the action. Enter asks every time, in \
     auto mode too; send a command with run_command instead.";
const CALL_NOT_RECORDED: &str = "The call cannot be recorded, so it is not carried out.";
const HELLO_NOT_RECORDED: &str = "The client cannot be recorded, so it is not admitted.";
const WRONG_ANSWER: &str = "Mimir could not answer this call.";
const NO_REASON: &str = "Mimir could not carry out this call.";
const WRONG_PROTOCOL: &str = "The client speaks another version of the control interface.";
const WRONG_ROLE: &str = "The role is not one a client may have (mcp or test).";
const TOO_MANY_CALLS: &str =
    "Too many calls in a short time; make fewer, and wait before the next.";
const TOO_MANY_HELLOS: &str = "Too many clients connected in a short time; try again later.";
const TOO_MANY_PANES: &str = "Clients opened as many panes as Mimir lets them; close one that is \
     no longer needed, or try again later.";
const JUST_REFUSED: &str = "The user did not confirm this very action a moment ago, so it is not \
     asked again now.";
const EMPTY_TEXT: &str = "The text is empty.";
const LONG_TEXT: &str = "The text is longer than 64 KiB.";
const BAD_NUMBER: &str = "A reference number is a whole number from 1 to 999999999.";
const NOT_A_LINK: &str = "Only an address in the plain form is opened: http or https, a host in \
     ASCII, no blanks or control characters, at most 2048 bytes.";
const NO_REMOTE: &str = "Mimir found no Git remote for the directory this pane works in.";
const UNKNOWN_FORGE: &str =
    "The Git remote of this pane is not on github.com or on a host with the \
     label gitlab; Mimir does not know how addresses look there.";
const NO_SUCH_KIND: &str = "The forge of this pane's remote has no such kind of reference: GitLab \
     has merge requests and issues, GitHub pull requests and issues.";
const UNREADABLE_REMOTE: &str = "The Git remote of this pane is not of a form Mimir reads.";
const TOO_MANY_OPENED: &str = "At most five addresses a minute are opened for a client; try again \
     later.";
const SIDE_WITHOUT_PANE: &str = "A side needs the pane to open beside.";
const EMPTY_COMMAND: &str = "The command is empty.";
const LONG_COMMAND: &str = "The command is longer than 4096 bytes.";
const KEYS_IN_COMMAND: &str = "A command holds no control characters but line breaks; a tab \
     would be typed and have the shell complete a word nobody judged. A key goes with send_key.";
const SSH_FILES: &str = "Mimir never lets a client reach SSH files, the programs that handle \
     keys, or Mimir's own files; no answer, rule or mode changes that.";
/// For a tool on the host of a profile that the user made a server
/// (`docs/SPEC.md`, "Wofür ein Profil ist"). Names neither the profile nor
/// its host.
pub const SERVER_PROFILE: &str = "This profile is a server for maintenance: Mimir reaches its \
     host for no client, and no answer, rule or mode changes that. The user connects there \
     in Mimir's window.";
const BAD_WAIT: &str = "A wait takes timeout_ms from 1 to 240000 (four minutes).";
const BAD_RECORD_LIMIT: &str = "A read of the record takes limit from 1 to 200.";
/// For a read of the record while the vault is locked: the record is sealed
/// with it ("Mit dem Vault verschlüsseln").
pub const VAULT_LOCKED: &str = "The record is sealed with the vault, and the vault is locked.";
const TOO_MANY_LEFT: &str =
    "Calls you left before their answer are still being carried out; try again in a while.";
const TOO_MANY_WAITS: &str = "Too many waits run at once; let one end before the next.";
const LINE_CHANGED: &str = "The line at the cursor changed while the user was asked, so what \
     the user confirmed is not what would run. Nothing was sent; ask again.";
const NOT_AT_PROMPT: &str = "The shell of this pane does not wait at its prompt, or Mimir cannot \
     tell; write the text with write_text and send Enter with send_enter instead.";
const PROMPT_GONE: &str =
    "The shell of this pane no longer waits at its prompt for this, or Mimir \
     cannot tell any more. Nothing was sent; call again, and the user is asked.";
/// For a call an approval of the user's had let through, where that approval
/// does not count any more right before it is carried out.
const APPROVALS_REST: &str = "What let this call through without a question does not count any \
     more. Nothing was done; call again, and the user is asked.";

/// What the user answers to a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// This call only.
    Once,
    /// This tool in this pane, until the pane is closed. Not stored.
    ForPane,
    /// A rule: this tool in every pane that is not isolated, or, for a
    /// link, this host. Stored.
    Always,
    /// Nothing. Also what no answer is.
    Refuse,
    /// Commands that begin with the first so many words the question
    /// offered, in this pane, until it is closed. Not stored.
    CommandForPane(usize),
    /// A rule: commands that begin with the first so many words the
    /// question offered, in every pane that is not isolated. Stored.
    CommandAlways(usize),
    /// The same as a rule in a set of approvals that is on in the pane: the
    /// one at this place among those the question named ([`Check::sets`]).
    CommandIntoSet { words: usize, set: usize },
}

impl Verdict {
    /// Whether it says more than a yes to this one call.
    pub fn lasts(self) -> bool {
        !matches!(self, Verdict::Once | Verdict::Refuse)
    }
}

/// Which answers a question offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// Once and no: a tool that reaches another machine.
    Once,
    /// Once, always for this host, and no: a link to a host not known.
    Host,
    /// Once, for this pane, always for this tool, and no.
    Tool,
    /// Once, for this pane, and no: a key that triggers something. The
    /// permission is for that key alone, and no rule covers a key.
    Pane,
    /// Once, commands that begin so in this pane, commands that begin so
    /// always, and no: a simple command with no danger.
    Command,
}

impl Offer {
    /// Whether an answer is one this question offers. "No" always is.
    pub fn offers(self, verdict: Verdict) -> bool {
        match (self, verdict) {
            (_, Verdict::Once | Verdict::Refuse) => true,
            (
                Offer::Command,
                Verdict::CommandForPane(words)
                | Verdict::CommandAlways(words)
                | Verdict::CommandIntoSet { words, .. },
            ) => words >= 1,
            (
                _,
                Verdict::CommandForPane(_)
                | Verdict::CommandAlways(_)
                | Verdict::CommandIntoSet { .. },
            ) => false,
            (Offer::Command, _) => false,
            (Offer::Once, _) => false,
            (Offer::Host, Verdict::Always) => true,
            (Offer::Host, Verdict::ForPane) => false,
            (Offer::Pane, verdict) => verdict == Verdict::ForPane,
            (Offer::Tool, _) => true,
        }
    }
}

/// Which answers the question before this call offers. The one place that
/// says which tools never get more than once and no.
pub fn offer_for(tool: &Tool) -> Offer {
    if asks_every_time(tool) {
        Offer::Once
    } else if matches!(tool, Tool::OpenLink { .. }) {
        Offer::Host
    } else if matches!(tool, Tool::SendKey { .. }) {
        Offer::Pane
    } else {
        Offer::Tool
    }
}

/// Whether a tool triggers what stands in the input of a pane: Enter, or
/// text that holds a line break or a control character (`write_text` of
/// level `Run`). Such a call is asked once, every time, and nothing
/// lasting covers it.
pub fn is_enter(tool: &Tool) -> bool {
    matches!(tool, Tool::SendEnter { .. } | Tool::RunCommand { .. })
        || (matches!(tool, Tool::WriteText { .. }) && tool.level() == Level::Run)
}

/// Whether a tool gives a pane a name, or takes it away (`name_pane`).
/// Asked once, every time, and nothing lasting covers it: a name decides
/// which pane the user takes for which. A name given when a pane is
/// opened is not this (`names_at_creation`): the new pane has no other
/// name yet, and the question a tool that opens on a host asks anyway
/// shows the name.
pub fn names_pane(tool: &Tool) -> bool {
    matches!(tool, Tool::NamePane { .. })
}

/// Whether a tool gives a folder another name (`rename_folder`). Asked
/// once, every time, and nothing lasting covers it, for the reason of
/// [`names_pane`]: a name decides which folder the user takes for which.
pub fn names_folder(tool: &Tool) -> bool {
    matches!(tool, Tool::RenameFolder { .. })
}

/// Whether a tool puts text or a key of level 3 into the input of a pane:
/// `write_text` without keys and `send_key` with a key that only moves or
/// edits. Such a call is asked every time where the pane does not wait for
/// it as the gate can prove (see the description of this module), and
/// nothing lasting covers the question.
pub fn types_into_pane(tool: &Tool) -> bool {
    matches!(tool, Tool::WriteText { .. } | Tool::SendKey { .. }) && tool.level() == Level::Write
}

/// Whether the user is asked before every call of this tool, with once and
/// no and nothing that lasts: a tool that reaches another machine, one
/// that triggers the input of a pane, one that names a pane or a folder,
/// and text or a key of level 3 where it is asked at all. No rule, no
/// permission for a pane and no mode covers it.
pub fn asks_every_time(tool: &Tool) -> bool {
    reaches_machine(tool)
        || is_enter(tool)
        || names_pane(tool)
        || names_folder(tool)
        || types_into_pane(tool)
        || ends_forward(tool)
}

/// Whether a tool ends a port forward (`remove_forward`). Where it is asked
/// at all (the forward is not one this client opened itself,
/// `own_forwards`), it is asked once, every time, and nothing lasting
/// covers it: a rule would let every client end every forward of the
/// user's.
pub fn ends_forward(tool: &Tool) -> bool {
    matches!(tool, Tool::RemoveForward { .. })
}

/// Whether a tool reaches another machine. The tools for sessions count
/// so also for a session on this machine ([`THIS_MACHINE`]): opening or
/// ending one is asked every time all the same. So does resuming an
/// earlier session of an agent, wherever it is: it brings what was said
/// in it into a pane clients may read.
pub fn reaches_machine(tool: &Tool) -> bool {
    matches!(
        tool,
        Tool::ConnectProfile { .. }
            | Tool::OpenHostSession { .. }
            | Tool::EndHostSession { .. }
            | Tool::AddForward { .. }
            | Tool::ResumeAgentSession { .. }
    )
}

/// Whether a tool opens a pane, on this machine or on a host.
fn opens_pane(tool: &Tool) -> bool {
    matches!(
        tool,
        Tool::OpenPane { .. }
            | Tool::ConnectProfile { .. }
            | Tool::OpenHostSession { .. }
            | Tool::ResumeAgentSession { .. }
    )
}

/// What a rule allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Allows {
    /// This tool, by its name, in every pane that is not isolated.
    Tool(String),
    /// Links to this host (lower case, with `:port` if it has one).
    Host(String),
    /// Simple commands that begin with these words, in every pane that is
    /// not isolated.
    Command(Vec<String>),
}

/// An approval rule as it is kept: the id of its entry and what it allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub id: String,
    pub allows: Allows,
}

/// What an entry of kind [`RULE_KIND`] holds: exactly one of the two. No
/// secret.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleValue {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    command: Option<Vec<String>>,
}

impl RuleValue {
    fn of(allows: &Allows) -> Self {
        let empty = Self {
            tool: None,
            host: None,
            command: None,
        };
        match allows {
            Allows::Tool(name) => Self {
                tool: Some(name.clone()),
                ..empty
            },
            Allows::Host(host) => Self {
                host: Some(host.clone()),
                ..empty
            },
            Allows::Command(words) => Self {
                command: Some(words.clone()),
                ..empty
            },
        }
    }

    /// What it allows, if it is a rule that can be: one thing, a tool that
    /// asks and may be allowed for good, or a host in the form of one.
    fn allows(&self) -> Option<Allows> {
        // Words are judged again as they are read: words that would be
        // dangerous, compound or refused today allow nothing.
        match (&self.tool, &self.host, &self.command) {
            (Some(name), None, None) if is_ruleable(name) => Some(Allows::Tool(name.clone())),
            (None, Some(host), None) if is_open_host(host) => Some(Allows::Host(host.clone())),
            (None, None, Some(words)) if command::is_rule_words(words) => {
                Some(Allows::Command(words.clone()))
            }
            _ => None,
        }
    }
}

/// Whether a tool of this name may be allowed by a rule: a tool there is,
/// that is neither one that reaches another machine, nor one that triggers
/// the input of a pane (Enter, text with a control character), nor one that
/// never asks about a tool (the links have their own rule, by host), nor
/// `send_key`: a rule by the name of the tool would cover Ctrl+C and Ctrl+D
/// where the user allowed Escape.
fn is_ruleable(name: &str) -> bool {
    Tool::NAMES.contains(&name)
        && !matches!(
            name,
            "connect_profile"
                | "open_host_session"
                | "end_host_session"
                | "open_link"
                | "open_reference"
                | "send_enter"
                | "send_key"
                | "write_text"
                | "run_command"
                | "name_pane"
                | "rename_folder"
                | "add_forward"
                | "remove_forward"
                | "resume_agent_session"
        )
}

/// The developer mode (`docs/SPEC.md`, "Entwicklermodus"): off unless the
/// user switched it on on the page "AI". Only the window changes it; no
/// tool reads or switches it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeveloperMode {
    /// The mode is on: the switches below count.
    pub on: bool,
    /// Commands that only reach another machine, `connect_profile` and
    /// `open_host_session` run without a question.
    pub ssh: bool,
    /// The mode is off after every start of Mimir. An entry that does not
    /// say reads as the safe value, as [`DeveloperMode::LEAST`] has it.
    #[serde(default = "off_at_start_unsaid")]
    pub off_at_start: bool,
}

/// What an entry of the developer mode without the field `off_at_start`
/// says: the mode goes off with every start.
fn off_at_start_unsaid() -> bool {
    DeveloperMode::LEAST.off_at_start
}

impl DeveloperMode {
    /// The least a developer mode can say: off, no switch, and off after
    /// every start. What is written and shown where the switches of the
    /// stored entry are nobody's word: it does not carry its seal, or that
    /// cannot be told (finding D8 of the review of 24 December 2026).
    pub const LEAST: Self = Self {
        on: false,
        ssh: false,
        off_at_start: true,
    };

    /// Whether the switch SSH counts right now.
    pub fn ssh_free(self) -> bool {
        self.on && self.ssh
    }

    /// This with one switch put to `on` and the others as they are.
    #[must_use]
    fn with(mut self, switch: DeveloperSwitch, on: bool) -> Self {
        match switch {
            DeveloperSwitch::Mode => self.on = on,
            DeveloperSwitch::Ssh => self.ssh = on,
            DeveloperSwitch::OffAtStart => self.off_at_start = on,
        }
        self
    }

    /// No more than either of the two says: on only where both are, and off
    /// after every start where either is.
    #[must_use]
    pub fn at_most(self, other: Self) -> Self {
        Self {
            on: self.on && other.on,
            ssh: self.ssh && other.ssh,
            off_at_start: self.off_at_start || other.off_at_start,
        }
    }

    /// Whether this gives something `before` did not: a switch that is on
    /// now and was not, or a mode that no longer goes off at the start.
    fn gives_beyond(self, before: Self) -> bool {
        (self.on && !before.on)
            || (self.ssh && !before.ssh)
            || (before.off_at_start && !self.off_at_start)
    }
}

/// One switch of the developer mode, as the user presses it on the page "AI"
/// ([`UserChange::DeveloperSwitch`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeveloperSwitch {
    /// The mode itself.
    Mode,
    /// SSH without a question.
    Ssh,
    /// Off after every start.
    OffAtStart,
}

/// Where a pane runs, as the window says when the user switches simple
/// commands in it ([`Gate::set_simple_commands`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneSite {
    /// On this machine: no SSH host and no profile.
    Local,
    /// On an SSH host. Simple commands run unasked there only while the
    /// developer mode with its switch SSH is on.
    Ssh,
}

/// The tmux session a pane shows, told apart from every other one, also
/// from a later one of the same name: what the switch of a pane is kept
/// for ([`Gate::set_pane_session`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneSession {
    /// The id of the SSH profile of its host; `None` on this machine.
    pub profile: Option<String>,
    /// Its name on Mimir's own tmux server there.
    pub session: String,
    /// When tmux made it, in seconds since 1970 by the clock of its host
    /// (`#{session_created}`).
    pub created: u64,
}

impl PaneSession {
    /// Where a pane that shows it runs.
    fn site(&self) -> PaneSite {
        match self.profile {
            Some(_) => PaneSite::Ssh,
            None => PaneSite::Local,
        }
    }
}

/// What an entry of kind [`SWITCH_KIND`] holds. No secret. A field more or
/// less makes the entry one that is not used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SwitchValue {
    /// `null` for a session on this machine.
    profile: Option<String>,
    session: String,
    created: u64,
    simple_commands: bool,
}

impl SwitchValue {
    /// The switch of this session, on.
    fn on(session: &PaneSession) -> Self {
        Self {
            profile: session.profile.clone(),
            session: session.session.clone(),
            created: session.created,
            simple_commands: true,
        }
    }

    /// Whether it is one Mimir could have written, and on.
    fn is_sound(&self) -> bool {
        self.simple_commands
            && self.created > 0
            && self.profile.as_deref().is_none_or(is_profile_id)
            && crate::tmux::check_session(&self.session).is_ok()
    }

    /// Whether it is for a session of this name on this host, whichever
    /// of that name.
    fn names(&self, profile: Option<&str>, session: &str) -> bool {
        self.profile.as_deref() == profile && self.session == session
    }

    /// Whether it is for this very session.
    fn is_for(&self, session: &PaneSession) -> bool {
        self.names(session.profile.as_deref(), &session.session) && self.created == session.created
    }
}

/// A permission the user gave for one pane ("for this pane"), as the page
/// "AI" lists it. Not stored: it ends with the pane or the run.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum PanePermission {
    /// This tool, by its name.
    Tool(String),
    /// This one key, by its name.
    Key(String),
    /// Simple commands that begin with these words.
    Command(Vec<String>),
}

/// What an entry of kind [`DANGER_KIND`] holds. No secret.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PatternValue {
    words: Vec<String>,
}

/// The user's own patterns as they hold, and whether that can be said.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PatternReading {
    /// Every pattern that holds: each one in the store, sealed or not (a
    /// pattern only makes Mimir stricter), and each one the seals keep
    /// whose removal the user did not make in the window. Sorted, each
    /// pair of words once.
    pub patterns: Vec<OwnPattern>,
    /// It cannot be said which patterns hold: a file of a pattern or a
    /// seal does not read, the key or the index of the seals does not read
    /// or is gone ([`SealState::Unreadable`]), or the vault is locked and
    /// its seals were never read in this run. Then every command asks.
    pub doubtful: bool,
}

/// The one reading of the user's own patterns, for the gate and for the
/// checking hook of agents (`docs/SPEC.md`, "Siegel über Einträge, die
/// Rechte geben oder etwas verbergen").
///
/// A pattern is removed only when the user removed it in the window with
/// the vault open: its seal goes then. Until that, the words its seal keeps
/// hold, whatever the store says now. Without a vault no removal could
/// ever have been proven, and the store is all there is, read as before
/// seals.
pub fn read_patterns(store: &Store, seals: &Seals) -> PatternReading {
    let reading = seals.reading();
    let sealed = !matches!(reading, Reading::Unsealed | Reading::Held(_));
    let mut doubtful = false;
    let mut patterns: Vec<OwnPattern> = Vec::new();
    match store.list::<PatternValue>(DANGER_KIND) {
        Ok(listing) => {
            // A file that does not read may have been a pattern.
            doubtful |= sealed && !listing.damaged.is_empty();
            patterns.extend(listing.live().filter_map(|entry| {
                let words = entry.value.as_ref()?.words.clone();
                command::is_pattern_words(&words).then(|| OwnPattern {
                    id: entry.id.clone(),
                    words,
                })
            }));
        }
        Err(_) => doubtful |= sealed,
    }
    let kept = match reading {
        Reading::Open(opened) => {
            doubtful |= opened.broken(DANGER_KIND);
            Some(opened.kept(DANGER_KIND))
        }
        Reading::Unsealed | Reading::Held(_) => Some(Vec::new()),
        Reading::Withheld(state) => {
            // The key or the index of the seals does not read, or is gone
            // although the vault lists it: what it held cannot be told, also
            // not whether a pattern was removed since the last read. What
            // that read kept holds as well.
            doubtful |= state == SealState::Unreadable;
            seals.remembered()
        }
    };
    match kept {
        Some(kept) => {
            for (id, value) in kept {
                match serde_json::from_value::<PatternValue>(value) {
                    Ok(kept) if command::is_pattern_words(&kept.words) => {
                        patterns.push(OwnPattern {
                            id,
                            words: kept.words,
                        });
                    }
                    _ => doubtful = true,
                }
            }
        }
        // Locked since the start: which removal was the user's is not
        // known.
        None => doubtful = true,
    }
    patterns.sort_by(|a, b| (&a.words, &a.id).cmp(&(&b.words, &b.id)));
    // A pattern in the store and the same one its seal keeps are one.
    patterns.dedup_by(|a, b| a.words == b.words && a.id == b.id);
    PatternReading { patterns, doubtful }
}

/// One of the user's own dangerous patterns: the id of its entry and its
/// words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnPattern {
    pub id: String,
    pub words: Vec<String>,
}

/// What the gate found in a command, a text or the line at the cursor, for
/// the question.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Check {
    /// Why it always asks; the question warns. Empty if it does not.
    pub dangers: Vec<Danger>,
    /// The line at the cursor as the screen shows it (before `send_enter`),
    /// one line, with what does not show written as its code, whole up to
    /// [`MAX_SHOWN_LINE`] characters. It came from a terminal: data.
    pub shown: Option<String>,
    /// The beginning a permission or a rule may be given for: the words
    /// [`Offer::Command`] offers. Empty where it offers none.
    pub words: Vec<String>,
    /// The user's sets of approvals that are on in the pane: such a rule can
    /// go into one of them. Empty where `words` is.
    pub sets: Vec<SetOffered>,
}

impl fmt::Debug for Check {
    /// The dangers by their words; of the line and the words only how
    /// long they are.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Check")
            .field(
                "dangers",
                &self.dangers.iter().map(Danger::word).collect::<Vec<_>>(),
            )
            .field("shown", &self.shown.as_ref().map(String::len))
            .field("words", &self.words.len())
            .field("sets", &self.sets.len())
            .finish()
    }
}

/// A future of the gate or of what it asks.
pub type Reply<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What a client is, for the audit log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// The adapter `mimir mcp`, started by an agent.
    Mcp,
    /// The AI built into Mimir.
    BuiltIn,
    /// The voice control.
    Voice,
    /// A test.
    Test,
}

impl Role {
    /// The four roles.
    pub const ALL: [Role; 4] = [Role::Mcp, Role::BuiltIn, Role::Voice, Role::Test];

    /// The role as it stands in `ClientMessage::Hello` and in the audit log.
    pub fn name(self) -> &'static str {
        match self {
            Role::Mcp => "mcp",
            Role::BuiltIn => "built_in",
            Role::Voice => "voice",
            Role::Test => "test",
        }
    }

    /// The role of that name, written exactly so.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.name() == name)
    }

    /// Whether a client that says hello may have this role. The built-in AI
    /// and the voice control are parts of Mimir: any process of the user
    /// can say hello, so none of them is believed to be one. They will come
    /// to the gate inside the program. A test is a client only of a program
    /// built with test mode (`docs/SPEC.md`, "Testmodus"; finding L8 of the
    /// audit of 25 December 2026), and there only in a run in test mode
    /// (`test_mode`, [`Gate::admit_test_clients`]): everywhere else the role
    /// is refused like any other word the gate does not take.
    fn is_for_clients(self, test_mode: bool) -> bool {
        match self {
            Role::Mcp => true,
            Role::Test => cfg!(feature = "test-mode") && test_mode,
            Role::BuiltIn | Role::Voice => false,
        }
    }
}

/// A client as the gate knows it after its `Hello`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientInfo {
    /// What the client says it is.
    pub role: Role,
    /// One line of at most 64 characters without control characters, hidden
    /// characters or quotes, and not a name of Mimir's own. For a client
    /// that came over the socket with its key the name the user gave it; for
    /// a test without one what it calls itself.
    pub name: String,
}

/// Sent to when the user is asked about a call ([`Service::call_telling`]).
pub type AskedNotice = tokio::sync::oneshot::Sender<()>;

/// What a server needs from whoever decides. The gate implements it.
pub trait Service: Send + Sync + 'static {
    /// Answers a `Hello`: the client and `ServerMessage::Welcome`, or
    /// `ServerMessage::Refused` without an id.
    ///
    /// The hello belongs to no connection and nobody asks it for a key: as
    /// with [`Service::call`], only Mimir itself and tests call this, never
    /// a server.
    fn hello(
        &self,
        protocol: u32,
        role: &str,
        name: &str,
    ) -> Result<(ClientInfo, ServerMessage), ServerMessage>;

    /// As `hello`, for a client on a connection, with its key and what the
    /// system says of its process. The server calls this one for every
    /// client, and [`Service::left`] for every connection it was called for
    /// with success. Without a default, so that no service is open because
    /// nobody thought of it.
    fn hello_from<'a>(
        &'a self,
        knock: &'a Knock<'a>,
    ) -> Reply<'a, Result<(ClientInfo, ServerMessage), ServerMessage>>;

    /// A connection ended before a whole hello came over it.
    fn no_hello(&self) {}

    /// The client on this connection was let in, and the server has no place
    /// for it. What it is told; `left` follows.
    fn no_place(&self, connection: u64, client: &ClientInfo) -> ServerMessage;

    /// Comes back when the client on this connection may not be there any
    /// more (the user removed it): the server ends the connection then, with
    /// whatever it waits for.
    fn ended(&self, connection: u64) -> Reply<'_, ()>;

    /// Answers a call with exactly one message that carries `id`.
    ///
    /// The call belongs to no connection, and the limits for clients do not
    /// hold for it: only Mimir itself and tests call this.
    fn call<'a>(&'a self, client: &'a ClientInfo, id: u64, tool: Tool) -> Reply<'a, ServerMessage>;

    /// As `call`, for a client on a connection. The server calls this one
    /// for every client. `connection` is not zero, and no other connection
    /// ever has the same number: it, and not the name the client chose,
    /// says whose call it is.
    fn call_from<'a>(
        &'a self,
        connection: u64,
        client: &'a ClientInfo,
        id: u64,
        tool: Tool,
    ) -> Reply<'a, ServerMessage> {
        let _ = connection;
        self.call(client, id, tool)
    }

    /// As `call_from`, for a client that wants to hear when the user is asked
    /// about the call: `told` is sent to at that moment, and dropped where
    /// nobody is asked. The default tells nothing.
    fn call_telling<'a>(
        &'a self,
        connection: u64,
        client: &'a ClientInfo,
        id: u64,
        tool: Tool,
        told: AskedNotice,
    ) -> Reply<'a, ServerMessage> {
        drop(told);
        self.call_from(connection, client, id, tool)
    }

    /// The connection has ended: nothing that was given to it holds on.
    fn left(&self, connection: u64) {
        let _ = connection;
    }

    /// The server is about to end this connection because another client
    /// needs its place (`crate::access_server`, `seats`). Called before
    /// `left`: whoever keeps the log says that it happened, and whether
    /// anything the user had given to the connection goes with it.
    fn gave_way(&self, connection: u64, client: &ClientInfo) {
        let _ = (connection, client);
    }
}

/// Whether clients are admitted at all, and which levels are switched on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessSettings {
    pub enabled: bool,
    pub levels: Levels,
}

// Written out although it could be derived: that access is off until the
// user switches it on is a decision, and it should stand where it is read.
#[allow(clippy::derivable_impls)]
impl Default for AccessSettings {
    /// Access is off. The levels are the default ones for the moment it is
    /// switched on.
    fn default() -> Self {
        Self {
            enabled: false,
            levels: Levels::default(),
        }
    }
}

/// Why the program did not carry out a tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: RefusalCode,
    /// A short sentence for the client. It must not repeat the text of a
    /// call or the content of a pane.
    pub message: String,
}

/// What carrying out a tool gave.
#[derive(Clone, PartialEq, Eq)]
pub enum Carried {
    /// Done, with nothing to return, and nothing said of what changed.
    Done,
    /// Done, with nothing to return: this changed, or nothing
    /// (`Change::Nothing`). Passed on only if it belongs to the call.
    Changed(Change),
    /// Text of a pane: terminal content. `marker`: where a later read with
    /// `since` starts, if the rows have lasting numbers.
    Content {
        pane: u64,
        text: String,
        complete: bool,
        marker: Option<u64>,
        /// How many cells hold something the text does not, because the
        /// screen does not show it. Only the number.
        blanked: u32,
    },
    /// The new pane.
    Opened { pane: u64 },
    /// The SSH profiles, as a client may know them.
    Profiles(Vec<ProfileInfo>),
    /// The sessions on a host that run without a pane, and whether the
    /// host could be asked.
    HostSessions {
        connected: bool,
        sessions: Vec<String>,
    },
    /// Which agent runs in a pane. `known` is false if nobody can tell
    /// what runs in the pane; `agent` is missing then, and also if no
    /// agent Mimir knows runs there. Nothing out of the session of an
    /// agent has a place in it.
    Agent {
        pane: u64,
        known: bool,
        agent: Option<AgentInfo>,
    },
    /// Who waits for the user, the one that has waited longest first: no
    /// more than pane, agent and host. The window has left out every pane
    /// whose waiting could come from the agent of an isolated pane; the
    /// gate leaves out isolated panes once more.
    Inbox(Vec<WaitingInfo>),
    /// The folders of the sidebar in their order, with their panes. The
    /// window has left out isolated panes; the gate does so once more.
    Folders(Vec<FolderInfo>),
    /// The id of the folder that was made.
    FolderCreated { folder: String },
    /// The newest entries of the record of the agents of a pane, as a
    /// client may get them: the core has left out everything of a time the
    /// pane was isolated, and before it. Data.
    Record {
        pane: u64,
        entries: Vec<RecordInfo>,
        complete: bool,
    },
    /// The port forwards of the profiles that stand.
    Forwards(Vec<PortForward>),
}

/// What the user is asked before a call of level `Level::Run` is carried
/// out.
#[derive(Clone, PartialEq, Eq)]
pub struct Confirmation {
    pub client: ClientInfo,
    pub tool: Tool,
    /// What the gate found in the command or the line, if it judged one.
    pub check: Option<Check>,
    /// Why nothing that lasts is offered; `None` where something is.
    pub once: Option<OnlyOnce>,
}

impl fmt::Debug for Confirmation {
    /// Names the client, the tool and the pane. The text of a
    /// `Tool::WriteText` is not printed.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Confirmation")
            .field("client", &self.client)
            .field("tool", &self.tool.name())
            .field("pane", &self.tool.pane())
            .field("check", &self.check)
            .field("once", &self.once)
            .finish_non_exhaustive()
    }
}

/// The program behind the gate: the core for what panes hold, the window
/// for how they are arranged.
pub trait Executor: Send + Sync + 'static {
    /// Every pane there is, isolated ones included.
    ///
    /// The gate asks this for `Tool::ListPanes` and before every call that
    /// names a pane, to refuse a pane that is not there in the same step as
    /// an isolated one.
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>>;

    /// Carries out a tool that passed every check. Never called with
    /// `Tool::ListPanes`, `Tool::WaitFor`, `Tool::CurrentAccess` or
    /// `Tool::ListPaneRights`: the gate answers those.
    ///
    /// A tool that has nothing to return is answered with
    /// `Carried::Changed`, saying what changed or `Change::Nothing` where
    /// the window found it so already; `Carried::Done` says nothing of it.
    fn carry_out(&self, tool: Tool) -> Reply<'_, Result<Carried, Refusal>>;

    /// Carries out `Tool::OpenPane` with a pane that begins in this directory
    /// of this machine: where the shell of the pane it comes from stands, as
    /// the system said it. The default opens it as `carry_out` does.
    fn open_in(&self, tool: Tool, _directory: String) -> Reply<'_, Result<Carried, Refusal>> {
        self.carry_out(tool)
    }

    /// Asks the user in Mimir's own window. `false` also if the window
    /// cannot ask.
    ///
    /// The gate drops the future when it stops waiting for the answer. The
    /// question has to go from the window with it: a yes that comes later
    /// carries nothing out.
    fn confirm(&self, question: Confirmation) -> Reply<'_, bool>;

    /// The same question with the answers `offer` says. The default knows
    /// no more than yes and no: a yes is "once".
    fn confirm_offer(&self, question: Confirmation, _offer: Offer) -> Reply<'_, Verdict> {
        Box::pin(async move {
            if self.confirm(question).await {
                Verdict::Once
            } else {
                Verdict::Refuse
            }
        })
    }

    /// The question as the gate puts it: with the answers `offer` says, and
    /// `shown` to call when the user can see it. The gate gives the user
    /// [`Shown::patience`] from that call on, and waits at most
    /// [`QUEUE_PATIENCE`] for it. The default shows the question at once
    /// and asks it as `confirm_offer` does.
    fn ask_user(&self, question: Confirmation, offer: Offer, shown: Shown) -> Reply<'_, Verdict> {
        let mut shown = shown;
        shown.now();
        self.confirm_offer(question, offer)
    }

    /// The user answered a question with more than "once", and no more than
    /// that came of it (`docs/SPEC.md`, "Jede Ursache hat ihre eigene Meldung"):
    /// for the window to say why. The call itself goes on. The default says it
    /// to nobody.
    fn no_more_than_once(&self, _why: Void) -> Reply<'_, ()> {
        Box::pin(async {})
    }

    /// The Git remote `origin` of the directory each of these panes works
    /// in, as an address on the web without a user or a password
    /// (`mimir_proto::Response::PaneRemote`), for the panes whose remote
    /// is known. The hosts are asked side by side; a pane whose host does
    /// not answer is left out. The gate never names an isolated pane. The
    /// default knows none.
    fn remotes(&self, _panes: Vec<u64>) -> Reply<'_, Vec<(u64, String)>> {
        Box::pin(async { Vec::new() })
    }

    /// Whether the shell of the pane waits at its prompt, as its host says
    /// (`mimir_proto::Request::ShellWaits`). `None` if nobody can tell;
    /// the gate then refuses `Tool::RunCommand`. The default cannot tell.
    ///
    /// `Some(false)` is no proof of anything: a host that cannot tell says
    /// it as well. Only `Some(true)` may let something through.
    fn shell_waits(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async { None })
    }

    /// Which agent sits at the terminal of the pane, as the system of this
    /// machine proves it or an SSH host says it now
    /// (`mimir_proto::Request::AgentInFront`). Only `InFront::Agent` may let
    /// something through. The default cannot tell.
    fn agent_in_front(&self, _pane: u64) -> Reply<'_, InFront> {
        Box::pin(async { InFront::Unknown })
    }

    /// The line at the cursor of the pane as its screen shows it, for the
    /// question before `Tool::SendEnter`. Terminal content: data. The
    /// default does not know it.
    fn cursor_line(&self, _pane: u64) -> Reply<'_, Option<String>> {
        Box::pin(async { None })
    }

    /// Whether the program in the pane has asked for pasted text to be
    /// marked (bracketed paste), as the terminal of the pane saw it. `None`
    /// if nobody can tell; the gate then takes it as not proven. The
    /// default cannot tell.
    fn bracketed_paste(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async { None })
    }

    /// Where the shell of the pane stands, and the homes of its user, as the
    /// system of its host says it (`mimir_proto::Request::ShellPlace`):
    /// never what a program in the pane says of itself. `None` if nobody can
    /// tell. The default cannot tell.
    fn shell_place(&self, _pane: u64) -> Reply<'_, Option<(String, Vec<String>)>> {
        Box::pin(async { None })
    }

    /// The panes that run in a box, as the core says it
    /// (`mimir_proto::Request::PaneRuntimes`): told to a client with the pane, so
    /// that it knows why it reaches less there. The default knows of none.
    fn boxed_panes(&self) -> Reply<'_, Vec<u64>> {
        Box::pin(async { Vec::new() })
    }

    /// The pane of this machine the process with this number runs in, proven
    /// by the line of its parents (`mimir_proto::Request::PaneOfProcess`).
    /// The default cannot tell.
    fn pane_of_process(&self, _number: u32) -> Reply<'_, Option<u64>> {
        Box::pin(async { None })
    }

    /// The calls of agents that Mimir's checking hook holds, of every pane,
    /// as the core says it (`mimir_proto::Request::HeldCalls`). The gate
    /// tells a client those of the one pane it asked for, and none of an
    /// isolated one. The default knows of none.
    fn held_calls(&self) -> Reply<'_, Vec<mimir_proto::HeldCall>> {
        Box::pin(async { Vec::new() })
    }

    /// Hands the core the answer of an AI client to a held call of `pane`
    /// (`mimir_proto::Request::AnswerHeld`), with the pane that client runs
    /// in itself where the system proved one. Only the gate calls it, after
    /// every one of its checks. The default answers nothing.
    fn answer_held(
        &self,
        _question: u64,
        _pane: u64,
        _yes: bool,
        _client_pane: Option<u64>,
    ) -> Reply<'_, mimir_proto::HeldOutcome> {
        Box::pin(async { mimir_proto::HeldOutcome::Gone })
    }

    /// Asks the core whether an Enter of an AI client may answer the
    /// question Mimir's checking hook has Claude Code ask in the terminal of
    /// `pane` (`mimir_proto::Request::AdmitEnter`), with the pane that
    /// client runs in itself where the system proved one; with `bind` the
    /// core writes its entries and lets one Enter through. Only the gate
    /// calls it, after its own checks (`held`). `HeldOutcome::Answered` is
    /// the one answer that lets anything go; the default never gives it.
    fn admit_enter(
        &self,
        _pane: u64,
        _client_pane: Option<u64>,
        _bind: bool,
    ) -> Reply<'_, mimir_proto::HeldOutcome> {
        Box::pin(async { mimir_proto::HeldOutcome::Gone })
    }

    /// Whether the program in the pane has switched to the alternate
    /// screen, as full-screen programs do (an editor, an agent's own
    /// screen), as the terminal of the pane saw it. `None` if nobody can
    /// tell; the gate then takes it as on: pasted text is no proof there
    /// (finding N8 of the fourth review). The default cannot tell.
    fn alternate_screen(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async { None })
    }

    /// Writes the text of a `Tool::WriteText` into the pane as pasted text
    /// and in no other way: between the paste marks while the program asks
    /// for them, else not at all (`mimir_proto::Request::PasteAsText`).
    /// Answered as `carry_out` answers that tool. The gate calls it in the
    /// place of `carry_out` where it let the text through because the
    /// program takes pasted text. The default writes nothing and refuses.
    fn write_as_paste(&self, _pane: u64, _text: String) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async { Err(fixed(RefusalCode::Busy, NO_PASTE)) })
    }

    /// Sends text and, with `enter`, an Enter to the agent program that is
    /// proven to sit at the terminal of the pane
    /// (`mimir_proto::Request::TalkTo`): the core proves it where it writes,
    /// sends the text as pasted text and the Enter alone, once the text was
    /// read. Without text it is the Enter alone. The gate calls it in the
    /// place of `carry_out` where it let the call through on that proof
    /// (`auto_mode::talking`). `permit` ends where the user takes back what
    /// the call rests on: whoever writes looks at it right before each write,
    /// and nothing more goes in then. The default sends nothing and refuses.
    fn talk_to(
        &self,
        _pane: u64,
        _text: Option<String>,
        _enter: bool,
        _permit: TalkPermit,
    ) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async { Err(fixed(RefusalCode::Busy, NO_TALK)) })
    }

    /// Whether the forward of this profile on this port of this machine,
    /// as it stands now, is one a client opened (`add_forward`) and that
    /// nobody has ended or replaced since. The gate lets a client end
    /// unasked only such a one, and only the client that opened it
    /// (`own_forwards`). The default cannot tell and says no: the user is
    /// asked.
    fn forward_of_a_client(&self, _profile: String, _local_port: u16) -> Reply<'_, bool> {
        Box::pin(async { false })
    }
}

/// Why text or a key of level 3 goes into a pane without a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unasked {
    /// Text for the shell of the pane, which waits at its prompt and has
    /// asked for pasted text to be marked: it goes in as pasted text, by
    /// [`Executor::write_as_paste`].
    Paste,
    /// A key that only moves or edits there
    /// ([`NamedKey::is_inert_at_a_prompt`]).
    Prompt,
    /// Text, a key or Enter for an agent that is proven to read the
    /// terminal of this pane, while the user lets AI clients work
    /// (`auto_mode::talking`). The one of the three that also lets a call
    /// of level 4 through.
    Talking,
}

impl Unasked {
    /// What the audit entry says of it. The first two rest on the same
    /// proof; how the text went in is no reason of its own.
    fn word(self) -> &'static str {
        match self {
            Unasked::Paste | Unasked::Prompt => SHELL_PROMPT,
            Unasked::Talking => PANE_TALKING,
        }
    }

    /// What a client is told where the proof no longer holds right before
    /// the call is carried out.
    fn gone(self) -> &'static str {
        match self {
            Unasked::Paste | Unasked::Prompt => PROMPT_GONE,
            Unasked::Talking => auto_mode::TALKING_GONE,
        }
    }
}

/// What the window can change at any moment.
struct State {
    /// What this run has on. What of it is in force the register of what the
    /// user took away says as well: [`Gate::settings`], never this.
    settings: AccessSettings,
    /// Since when each level is on (`level_since`), for the page "AI" alone.
    levels_since: BTreeMap<Level, LevelSince>,
    /// How often each of it was taken when it went on (`machine`).
    noted: machine::Noted,
    /// What was taken on the machine and is not in the log yet
    /// ([`Gate::log_machine_takings`]).
    unlogged: Vec<MachineItem>,
    /// Those of them the log refused last time: counted once, not at every try.
    told_missing: Vec<MachineItem>,
    isolated: BTreeSet<u64>,
    patience: Duration,
    remotes_patience: Duration,
    /// Where the rules are kept, and where that is.
    hosts: Option<(Arc<Store>, std::path::PathBuf)>,
    /// What holds while there is a data directory that does not open
    /// (`place`): never the same as having none.
    lacking: place::Lacking,
    /// What the user allowed for a pane, and to whom.
    pane_allowed: BTreeSet<Permitted>,
    /// How often each pane was isolated: a permission is not kept if this
    /// changed while its question stood.
    isolations: BTreeMap<u64, u64>,
    /// The developer mode as the user left it. Where there is a vault it
    /// holds only while its entry carries its seal ([`Gate::developer`]).
    developer: DeveloperMode,
    /// The settings preset that was chosen last, as this run has it
    /// ([`Gate::chosen_preset`]).
    chosen_preset: Option<crate::presets::PresetId>,
    /// What the user is asked before a preset opens it, for the one yes that
    /// may come ([`Gate::open_preset`]).
    preset_asked: Option<apply_preset::Asked>,
    /// Where the seals of what grants rights are checked and made. Without
    /// a vault entries count as stored.
    seals: Seals,
    /// The panes the window brought back from a remembered session whose
    /// entry says it is not isolated: the id of that entry. Such a pane
    /// reaches clients only while the entry carries its seal (or there is
    /// no vault); checked on every look, so that opening the vault releases
    /// it at once ([`Gate::is_isolated`]).
    held: BTreeMap<u64, String>,
    /// The SSH profile of each pane on a host, as the window says: a pane
    /// whose profile counts as a server is kept from clients like an
    /// isolated one, also where only its missing seal makes it one, and
    /// where its entry is gone ([`ProfileStanding::keeps_from_clients`]).
    pane_profiles: BTreeMap<u64, String>,
    /// The panes without a known session in which the user lets simple
    /// commands run unasked, and where each runs. In memory only: the
    /// switch of a pane whose session is known is an entry of the store
    /// ([`SWITCH_KIND`]).
    simple: BTreeMap<u64, PaneSite>,
    /// The panes in auto mode, and those clients opened that may take it
    /// over (`auto_mode`). In memory only, for this run.
    auto: auto_mode::AutoPanes,
    /// The panes whose session another window has isolated (`elsewhere`).
    elsewhere: elsewhere::Elsewhere,
    /// The session each pane shows, where the window could say it
    /// ([`Gate::set_pane_session`]).
    sessions: BTreeMap<u64, PaneSession>,
    /// The ids of entries of [`SWITCH_KIND`] that ended in this run and
    /// could not be deleted: they count for nothing all the same.
    ended_switches: BTreeSet<String>,
    /// The highest level the user gave panes whose session is not known, or
    /// whose entry could not be written: for this run only.
    own_levels: BTreeMap<u64, Level>,
    /// The sets of approvals the user chose for panes whose session is not
    /// known, or whose entry could not be written: for this run only.
    own_sets: BTreeMap<u64, BTreeSet<String>>,
    /// The session each pane shows, by its host and its name
    /// ([`Gate::set_pane_place`]): known before `sessions`.
    places: BTreeMap<u64, SessionPlace>,
    /// When each client had an address opened, within the last minute.
    opened: HashMap<(&'static str, String), VecDeque<u64>>,
    opened_all: VecDeque<u64>,
    /// How much each client used up of [`CALLS_OF_A_CLIENT`], and all
    /// together of [`CALLS_OF_ALL_CLIENTS`].
    calls: HashMap<(&'static str, String), Pace>,
    calls_all: Pace,
    hellos: Pace,
    /// Who is on which connection, and which clients are gone (`clients`).
    clients: clients::Connections,
    /// When the log last got an entry for a call and for a hello over the
    /// limit.
    calls_noted: Option<u64>,
    hellos_noted: Option<u64>,
    /// The panes clients opened that are open still, and who opened each.
    client_panes: BTreeMap<u64, (&'static str, String)>,
    panes_opened: Pace,
    /// The questions the user refused or did not answer lately, oldest
    /// first: when, and what was asked ([`Gate::question_key`]).
    refused: VecDeque<(u64, u64)>,
    /// How many waits each client has right now, and all together.
    waits: HashMap<(&'static str, String), usize>,
    waits_all: usize,
    /// The tools that are carried out for clients that have left.
    left_work: open_call::LeftWork,
    /// The port forwards clients opened, and over which connection.
    own_forwards: own_forwards::OwnForwards,
    /// Whether a client may say hello as a test: only in a run in test
    /// mode ([`Gate::admit_test_clients`]).
    test_clients: bool,
    /// The tickets for what gives an AI more (`widening`).
    widenings: widening::Widenings,
    /// The panes that were closed, the newest [`CLOSED_KEPT`].
    closed: BTreeSet<u64>,
    /// What the user has taken away and what is not written down yet, by
    /// the number of the change: it holds already ([`Gate::begin`]).
    taken: BTreeMap<u64, Taken>,
    changes: u64,
    /// How often the user took something away ([`State::took_away`], the
    /// one place that counts it). Whatever gives a right is written only if
    /// this is what it was when the giving was begun ([`Gate::gives`]): the
    /// user's later "no" stands.
    takes: u64,
    /// The same of what other windows took from the clients of the control
    /// interface, as of the last look ([`Gate::hear_of_others`]).
    clients_heard: u64,
    /// And of every "no" of theirs, whatever it was about.
    nos_heard: u64,
}

/// A right the user took away.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Taken {
    /// Simple commands ask in this pane.
    Simple(u64),
    /// The developer mode or its switch SSH is off.
    Developer { on: bool, ssh: bool },
    /// The rule with this id allows nothing.
    Rule(String),
    /// This pane has at most this level.
    Level(u64, Level),
    /// This set of approvals is off in this pane.
    PaneSet(u64, String),
    /// The set with this id allows nothing.
    Set(String),
    /// The rule with this word in this set allows nothing.
    SetRule(String, String),
    /// This client has at most this level.
    ClientLevel(String, Level),
}

/// A change that holds in memory as far as it takes something away, and is not
/// on the disk yet ([`Gate::mark`]).
struct Marked {
    change: UserChange,
    taken: Option<u64>,
    dropped: bool,
    seen: Seen,
}

impl State {
    /// The level a client has of this one, by what the user has just taken.
    fn client_at_most(&self, client: &str, highest: Level) -> Level {
        self.taken
            .values()
            .filter_map(|taken| match taken {
                Taken::ClientLevel(of, level) if of == client => Some(*level),
                _ => None,
            })
            .fold(highest, Level::min)
    }

    fn takes_simple(&self, pane: u64) -> bool {
        self.taken
            .values()
            .any(|taken| *taken == Taken::Simple(pane))
    }

    fn takes_rule(&self, id: &str) -> bool {
        self.taken
            .values()
            .any(|taken| matches!(taken, Taken::Rule(gone) if gone == id))
    }

    /// The developer mode without what the user has just taken away.
    fn left_of(&self, mut mode: DeveloperMode) -> DeveloperMode {
        for taken in self.taken.values() {
            if let Taken::Developer { on, ssh } = taken {
                mode.on &= !on;
                mode.ssh &= !ssh;
            }
        }
        mode
    }
}

/// Something the user changes in the window about what clients may do.
///
/// Each of these is written into the audit log and the store. The log can
/// keep a writer waiting: another Mimir holds its lock. So the window's
/// thread only begins a change ([`Gate::begin`]), and another thread
/// finishes it ([`Gate::finish`]).
///
/// What takes a right away is whole when `begin` returns: the stored entry
/// is gone or says less, and so does its seal as far as the vault lets it
/// (`at_click`). `finish` writes the log for it. What gives a right is done
/// by `finish` alone, after its entry in the log, and only if nothing was
/// taken away since it was begun ([`Gate::gives`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserChange {
    /// [`Gate::set_isolated`]
    Isolated { pane: u64, isolated: bool },
    /// [`Gate::set_simple_commands`]
    SimpleCommands { pane: u64, site: PaneSite, on: bool },
    /// [`Gate::set_auto_mode`]
    AutoMode { pane: u64, site: PaneSite, on: bool },
    /// Auto mode off in every pane, whichever has it: always a no, also
    /// where none has it yet and a yes still waits for its turn (finding M4
    /// of the review of `cee393bc`).
    AutoModeAllOff,
    /// [`Gate::set_open`]: the user's one switch, "AI may work". With it
    /// every pane that is not isolated is in auto mode
    /// (`auto_mode::open`).
    Open { on: bool },
    /// [`Gate::set_developer`]
    Developer(DeveloperMode),
    /// One switch of the developer mode, as the page "AI" has it pressed.
    /// [`Gate::begin`] puts it to the switches that count at that moment
    /// ([`Gate::developer_switches`]): the page never says what the others
    /// are, which it may have read from an entry nobody sealed, or while
    /// the vault stood otherwise (finding E1 of the third review of 24
    /// December 2026).
    DeveloperSwitch(DeveloperSwitch, bool),
    /// [`Gate::set_pane_level`]
    PaneLevel { pane: u64, highest: Level },
    /// [`Gate::set_pane_place`]: no change of the user's, but what the
    /// highest level of a pane is kept for.
    PanePlace {
        pane: u64,
        profile: Option<String>,
        session: String,
        /// Mimir made this session itself just now, and did not find it
        /// running.
        new: bool,
    },
    /// [`Gate::remove_rule`]
    RuleRemoved(String),
    /// [`Gate::set_pane_set`]
    PaneSet { pane: u64, set: String, on: bool },
    /// [`Gate::remove_set`]
    SetRemoved(String),
    /// [`Gate::remove_set_rule`]
    SetRuleRemoved { set: String, rule: String },
    /// [`Gate::add_bar_rule`]
    BarRuleAdded { list: String, rule: Vec<String> },
    /// [`Gate::local_hook_asks`]
    LocalHookAsks,
    /// [`Gate::remove_client`]
    ClientRemoved(String),
    /// The highest level of the client with this id (`clients`).
    ClientLevel { client: String, highest: Level },
    /// The client with this id is pinned to no program any more.
    ClientUnpinned(String),
    /// [`Gate::forget_pane`]
    PaneForgotten(u64),
}

impl UserChange {
    /// Whether it takes a right away or may: decided by what it says and
    /// never by what is stored at that moment, for that is what the change
    /// before it may still be about to write (finding C2 of the review of
    /// 24 December 2026). A level below the highest caps the pane, also
    /// where it raises what is written.
    fn takes(&self) -> bool {
        match self {
            UserChange::Isolated { isolated, .. } => *isolated,
            UserChange::SimpleCommands { on, .. }
            | UserChange::AutoMode { on, .. }
            | UserChange::PaneSet { on, .. } => !on,
            UserChange::Open { on } => !on,
            UserChange::Developer(mode) => !mode.on || !mode.ssh || mode.off_at_start,
            // What `begin` makes of it is asked, never this.
            UserChange::DeveloperSwitch(switch, on) => {
                (*switch == DeveloperSwitch::OffAtStart) == *on
            }
            UserChange::PaneLevel { highest, .. } | UserChange::ClientLevel { highest, .. } => {
                *highest < Level::Run
            }
            UserChange::ClientRemoved(_)
            | UserChange::RuleRemoved(_)
            | UserChange::SetRemoved(_)
            | UserChange::SetRuleRemoved { .. }
            | UserChange::BarRuleAdded { .. }
            | UserChange::AutoModeAllOff
            | UserChange::LocalHookAsks => true,
            UserChange::PanePlace { .. }
            | UserChange::PaneForgotten(_)
            | UserChange::ClientUnpinned(_) => false,
        }
    }
}

/// A change that was begun and has to be finished.
#[derive(Debug)]
#[must_use = "a change that is begun has to be finished"]
pub struct Begun {
    change: UserChange,
    /// Its number among what was taken away, if it takes something away.
    taken: Option<u64>,
    /// The pane that was forgotten had a switch that lived in memory.
    dropped: bool,
    /// It gives an AI more and came without its ticket: nothing was begun.
    refused: bool,
    /// How many takings were begun up to this change, itself included:
    /// what it gives is written only while that is still so.
    seen: Seen,
    /// What the click itself did on the disk.
    click: Click,
}

/// What [`Gate::may_switch_on`] found.
enum SwitchOn {
    Refused,
    /// The session of the pane is not known: the switch lives for this run.
    InMemory,
    /// The switch is an entry for this session.
    ForSession(PaneSession, Arc<Store>),
}

/// Tells the milliseconds since the Unix epoch. Shared with the calls that
/// are still open ([`OpenCall`]).
type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// A permission for a pane: what the user allowed there, and to whom. It
/// lasts until the pane is closed or isolated or the connection ends.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Permitted {
    pane: u64,
    to: Caller,
    allows: InPane,
}

/// Who makes a call. The connection tells two clients of one name apart;
/// it is zero for a call that came over none.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Caller {
    connection: u64,
    role: &'static str,
    name: String,
}

/// What a permission for a pane covers.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum InPane {
    /// This tool.
    Tool(&'static str),
    /// `send_key` with this key and no other.
    Key(&'static str),
    /// Commands that begin with these words.
    Command(Vec<String>),
}

impl InPane {
    /// What "for this pane" allows for a call of this tool.
    fn of(tool: &Tool) -> Self {
        match tool {
            Tool::SendKey { key, .. } => InPane::Key(key.name()),
            other => InPane::Tool(other.name()),
        }
    }
}

/// The agents of the panes as the window pushed them last, with their
/// directories (never told to a client as such), and which panes are not
/// on this machine. Only [`told_agents`] reads them.
#[derive(Default)]
struct Agents {
    agents: Vec<PaneAgent>,
    remote: BTreeSet<u64>,
    /// The window has told the agents at least once. Before, it cannot be
    /// said that a pane has none.
    told: bool,
}

/// Decides about every call of every client. See the description of this
/// module for the order of the checks.
///
/// The gate keeps no lock while it waits for the executor or the user:
/// several clients may call at once, and the window may change the settings
/// and the isolation of a pane at any moment. A call has to be awaited on a
/// tokio runtime with a timer, because the wait for the user's answer has a
/// time limit.
pub struct Gate {
    executor: Arc<dyn Executor>,
    audit: Arc<dyn AuditSink>,
    /// Milliseconds since the Unix epoch.
    clock: Clock,
    /// Shared with the tools that are being carried out ([`Carrying`]): one
    /// whose client has left still counts the pane it opened.
    state: Arc<Mutex<State>>,
    /// One change of the switches of panes at a time, so that an isolation
    /// or an end of the developer mode finds the entry a switching has just
    /// written. Taken before `state`, never while it is held.
    switching: Mutex<()>,
    /// The turn at what the store keeps of rights: a click that takes one
    /// away, and the one write of a change that gives one. Held for writes
    /// of the store and of the seals only, never while anything waits for
    /// the log or for `switching`; taken after `switching` where both are,
    /// and never with `state` locked.
    kept: Mutex<()>,
    /// The agents, and the bell every wait listens to.
    agents: watch::Sender<Agents>,
    /// The bell every connection of a client listens to: whether that client
    /// may still be there is looked at anew ([`Gate::look_at_clients`]).
    clients_bell: watch::Sender<()>,
    /// What the user took from clients while the vault was locked.
    client_nos: ClientsBeside,
    /// That the user said no at all, for the other windows (`yes`).
    later_no: LaterNo,
    /// The yeses that came to nothing, and why ([`Gate::take_void`]).
    misses: held_up::Misses,
    /// Makes the keys of refused questions, so that no text is kept.
    hasher: RandomState,
    /// When this gate was made, by the clock of the system (the one tmux
    /// dates its sessions by): a session from before may have had a level.
    began: u64,
    /// This gate, for a question that stands on without its call
    /// ([`Gate::answers_at_once`]).
    itself: OnceLock<Weak<Gate>>,
}

impl Gate {
    /// A gate with access switched off. Entries carry the time of the
    /// system's clock.
    pub fn new(executor: Arc<dyn Executor>, audit: Arc<dyn AuditSink>) -> Self {
        Self::with_clock(executor, audit, system_clock)
    }

    /// As `new`, with a clock that tells the milliseconds since the Unix
    /// epoch.
    pub fn with_clock(
        executor: Arc<dyn Executor>,
        audit: Arc<dyn AuditSink>,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> Self {
        let settings = AccessSettings::default();
        let levels_since = level_since::from_the_start(settings.levels, clock());
        Self {
            executor,
            audit,
            clock: Arc::new(clock),
            state: Arc::new(Mutex::new(State {
                settings,
                levels_since,
                noted: machine::Noted::default(),
                unlogged: Vec::new(),
                told_missing: Vec::new(),
                isolated: BTreeSet::new(),
                patience: CONFIRM_PATIENCE,
                remotes_patience: REMOTES_PATIENCE,
                hosts: None,
                lacking: place::Lacking::default(),
                pane_allowed: BTreeSet::new(),
                isolations: BTreeMap::new(),
                developer: DeveloperMode::default(),
                chosen_preset: None,
                preset_asked: None,
                seals: Seals::none(),
                held: BTreeMap::new(),
                pane_profiles: BTreeMap::new(),
                simple: BTreeMap::new(),
                auto: auto_mode::AutoPanes::default(),
                elsewhere: elsewhere::Elsewhere::default(),
                sessions: BTreeMap::new(),
                ended_switches: BTreeSet::new(),
                own_levels: BTreeMap::new(),
                own_sets: BTreeMap::new(),
                places: BTreeMap::new(),
                opened: HashMap::new(),
                opened_all: VecDeque::new(),
                calls: HashMap::new(),
                calls_all: Pace::default(),
                hellos: Pace::default(),
                clients: clients::Connections::default(),
                calls_noted: None,
                hellos_noted: None,
                client_panes: BTreeMap::new(),
                panes_opened: Pace::default(),
                refused: VecDeque::new(),
                waits: HashMap::new(),
                waits_all: 0,
                left_work: open_call::LeftWork::default(),
                own_forwards: own_forwards::OwnForwards::default(),
                test_clients: false,
                widenings: widening::Widenings::default(),
                closed: BTreeSet::new(),
                taken: BTreeMap::new(),
                changes: 0,
                takes: 0,
                clients_heard: 0,
                nos_heard: 0,
            })),
            switching: Mutex::new(()),
            kept: Mutex::new(()),
            agents: watch::Sender::new(Agents::default()),
            clients_bell: watch::Sender::new(()),
            client_nos: ClientsBeside::new(),
            later_no: LaterNo::default(),
            misses: held_up::Misses::default(),
            hasher: RandomState::new(),
            began: system_clock(),
            itself: OnceLock::new(),
        }
    }

    /// The agents of the panes as the core reported them to the window,
    /// and which panes are on an SSH host. Only the window calls this,
    /// every time they change; every wait looks again.
    pub fn set_agents(&self, agents: Vec<PaneAgent>, remote: BTreeSet<u64>) {
        self.agents.send_replace(Agents {
            agents,
            remote,
            told: true,
        });
    }

    /// How many waits (`wait_for`) run right now.
    pub fn waits(&self) -> usize {
        self.state().waits_all
    }

    /// Wakes every wait to look again. Never called with the state locked.
    fn ring(&self) {
        self.agents.send_modify(|_| {});
    }

    /// Holds for every check from now on, also for calls that are waiting
    /// for the user's answer. What goes off stays off after a restart
    /// (`machine`).
    pub fn set_settings(&self, settings: AccessSettings) {
        // Something that goes on needs its ticket
        // ([`Gate::set_settings_ticketed`]); what goes off with it does.
        // Access off is a word of its own, also where it is off already: a
        // yes that would switch it on may still wait for its turn (finding
        // C2, and M2 of the review of 26 December 2026). It is in memory alone,
        // and waits for nothing.
        if !settings.enabled {
            let untold = {
                let mut state = self.state();
                state.settings.enabled = false;
                // Without access nothing works, and the switch says so.
                state.end_open(AutoEnd::User);
                state.took_away()
            };
            self.tell(untold);
        }
        let before = self.settings();
        let goes_off = Level::ALL
            .into_iter()
            .filter(|level| before.levels.allows(*level) && !settings.levels.allows(*level));
        let goes_off: Vec<MachineItem> = goes_off.map(MachineItem::Level).collect();
        if !goes_off.is_empty() {
            self.take_on_machine(&goes_off);
        }
        self.ring();
    }

    /// The same for a caller that has the turn at the disk already, and that of
    /// all windows for a level that goes on. `false` if one could not be given
    /// back where it was taken.
    fn set_settings_in_turn(
        &self,
        settings: AccessSettings,
        _: &std::sync::MutexGuard<'_, ()>,
        yes: Option<Yes<'_>>,
    ) -> bool {
        let clicked = self.state().seen().elsewhere;
        let done = self.put_settings_in_turn(settings, clicked, yes);
        self.ring();
        done
    }

    /// Marks a pane as isolated or not. Only the window calls this: there
    /// is no tool for it, and there must never be one.
    ///
    /// A pane that is to begin isolated has to be marked before
    /// `Executor::panes` reports it; until then the gate takes it for an
    /// ordinary pane.
    pub fn set_isolated(&self, pane: u64, isolated: bool) {
        self.finish(self.begin(UserChange::Isolated { pane, isolated }));
    }

    /// Begins a change of the user's in the window. Never waits for the
    /// audit log or a thread that does, and for the turn of all windows only a
    /// moment ([`Gate::all_windows`]): for the window's own thread. A change
    /// that writes a register waits for the turn there, a few seconds at most. Whatever takes a right away holds when this
    /// returns, in this run and after it: an isolation, a switch that goes
    /// off, a rule that is removed. Its entry is written here, with one
    /// write of the store, and where the vault is open its seal with one of
    /// the vault (`at_click`; finding R6 of the seventh review). While the
    /// vault is locked or gone the entry is written all the same: no entry,
    /// or one that says less than its seal, gives nothing
    /// (`docs/SPEC.md`, "Was der Nutzer am Zugang der KI ändert"). What
    /// gives a right holds once the change is finished, after its entry in
    /// the log.
    pub fn begin(&self, change: UserChange) -> Begun {
        // What gives an AI more needs its ticket ([`Gate::begin_ticketed`]).
        // Refused here, whoever calls: nothing changes, and finishing it
        // says that nothing came of it.
        if self.widens(&change) {
            return Begun {
                seen: self.state().seen(),
                change,
                taken: None,
                dropped: false,
                click: Click::default(),
                refused: true,
            };
        }
        self.begin_anyway(change, false)
    }

    /// Whether a change gives a pane or a client a higher level than it has.
    /// Where the user said yes to it, it is no "no" for the other windows: two
    /// that raise at the same time would void each other for ever. Not with the
    /// state locked.
    fn is_a_raise(&self, change: &UserChange) -> bool {
        matches!(
            change,
            UserChange::PaneLevel { .. } | UserChange::ClientLevel { .. }
        ) && self.widens(change)
    }

    /// [`Gate::begin`] without the question whether it gives an AI more.
    /// `raises`: [`Gate::is_a_raise`].
    fn begin_anyway(&self, change: UserChange, raises: bool) -> Begun {
        // In force before anything is waited for: a yes that waits for the turn
        // of all windows has the one at the disk in its hands (M1 of the review
        // of `2e04a65b..a121c498`).
        let change = self.as_meant(change);
        let marked = self.mark(change, raises, self.state());
        self.ring();
        // One at the disk at a time: a write that gives is either done
        // before this, and then what this takes goes over it, or it comes
        // after and sees that something was taken.
        let turn = self.kept_turn();
        let begun = self.to_disk(marked);
        drop(turn);
        self.has_begun(&begun);
        begun
    }

    /// Whoever waits looks again. For the caller of [`Gate::to_disk`], with no
    /// turn in its hands any more.
    fn has_begun(&self, begun: &Begun) {
        self.ring();
        // A connection of a client that is gone ends now.
        if matches!(begun.change, UserChange::ClientRemoved(_)) {
            self.look_at_clients();
        }
    }

    /// A switch of the developer mode put to the others as they count now.
    fn as_meant(&self, change: UserChange) -> UserChange {
        match change {
            UserChange::DeveloperSwitch(switch, on) => {
                UserChange::Developer(self.developer_switches().with(switch, on))
            }
            change => change,
        }
    }

    /// Has a change hold in memory as far as it takes, and tells the other
    /// windows. Waits for no lock but the state, which it is handed so that a
    /// yes can ask in the same look whether it is still the last word.
    /// [`Gate::to_disk`] does the rest. `raises`: [`Gate::is_a_raise`].
    fn mark(&self, change: UserChange, raises: bool, mut state: MutexGuard<'_, State>) -> Marked {
        let mut dropped = false;
        let takes = match &change {
            UserChange::Isolated { pane, isolated } => {
                state.lacking.heard(*pane, *isolated);
                state.heard_here(*pane, *isolated);
                if *isolated {
                    // Nothing that was allowed for it stays.
                    state.pane_allowed.retain(|allowed| allowed.pane != *pane);
                    // Nor what the user is being asked right now.
                    *state.isolations.entry(*pane).or_default() += 1;
                    state.isolated.insert(*pane);
                    state.end_auto(*pane, AutoEnd::Isolated);
                } else {
                    state.isolated.remove(pane);
                }
                None
            }
            UserChange::SimpleCommands { pane, on, .. } => (!on).then_some(Taken::Simple(*pane)),
            // It lives in memory alone, so its end is whole here.
            UserChange::AutoMode { pane, on, .. } => {
                if !on {
                    state.end_auto(*pane, AutoEnd::User);
                    // And the user's one switch does not take it again.
                    state.declines_open(*pane);
                }
                None
            }
            // In one look, with what was to take it over.
            UserChange::AutoModeAllOff => {
                state.end_all_auto();
                None
            }
            // In memory alone as well: off is whole here, with every pane
            // that was open by it.
            UserChange::Open { on } => {
                if !on {
                    state.end_open(AutoEnd::User);
                }
                None
            }
            UserChange::Developer(mode) => (!mode.on || !mode.ssh).then(|| {
                state.end_ssh_auto();
                Taken::Developer {
                    on: !mode.on,
                    ssh: !mode.ssh,
                }
            }),
            // Made one of the mode above.
            UserChange::DeveloperSwitch(..) => None,
            // Where it raises the level nothing is taken: of this one and
            // what is written the lower holds. A lower one is a no for the
            // text that is on its way to the agent there as well (finding M2
            // of the review of `d5067bfd..52146341`).
            UserChange::PaneLevel { pane, highest } => {
                if !raises {
                    state.end_talks(|of| of == *pane);
                }
                Some(Taken::Level(*pane, *highest))
            }
            // Known from now on, before the next call: what is kept for
            // the session holds for the pane.
            UserChange::PanePlace {
                pane,
                profile,
                session,
                new: _,
            } => {
                if let Some(place) = SessionPlace::sound(profile.clone(), session.clone()) {
                    if !state.closed.contains(pane) {
                        state.places.insert(*pane, place);
                    }
                }
                None
            }
            UserChange::RuleRemoved(id) => Some(Taken::Rule(id.clone())),
            UserChange::PaneSet { pane, set, on } => {
                (!on).then(|| Taken::PaneSet(*pane, set.clone()))
            }
            UserChange::SetRemoved(id) => Some(Taken::Set(id.clone())),
            UserChange::SetRuleRemoved { set, rule } => {
                Some(Taken::SetRule(set.clone(), rule.clone()))
            }
            // As with a pane: of this one and what is written the lower holds.
            // And no text of a client goes on to an agent on what was looked
            // up before: of every client, for the gate does not ask first
            // whose call is on its way. One that is hit says so, and its
            // client calls again.
            UserChange::ClientLevel { client, highest } => {
                if !raises {
                    state.end_talks(|_| true);
                }
                Some(Taken::ClientLevel(client.clone(), *highest))
            }
            // The click writes it, and every check reads the entry anew.
            UserChange::BarRuleAdded { .. }
            | UserChange::LocalHookAsks
            | UserChange::ClientUnpinned(_) => None,
            // Gone for this run, also where its entry cannot be deleted.
            UserChange::ClientRemoved(client) => {
                state.clients.removed(client);
                // Nor does its Enter go in seconds later.
                state.end_talks(|_| true);
                None
            }
            UserChange::PaneForgotten(pane) => {
                dropped = Self::forget_in(&mut state, *pane);
                None
            }
        };
        let taken = takes.map(|takes| {
            state.changes = state.changes.wrapping_add(1);
            let number = state.changes;
            state.taken.insert(number, takes);
            number
        });
        // The window isolates a pane by itself until it knows whose it is: that
        // is no word of the user's for the other windows.
        let is_the_windows = matches!(&change, UserChange::Isolated { pane, .. }
            if state.widenings.is_the_windows_own(*pane));
        let untold = change.takes().then(|| state.took_away());
        // Before the click writes anything: what it finds of another window
        // the user has not seen.
        let seen = state.seen();
        drop(state);
        match untold {
            Some(untold) if is_the_windows || raises => untold.stays_here(),
            Some(untold) => self.tell(untold),
            None => {}
        }
        Marked {
            change,
            taken,
            dropped,
            seen,
        }
    }

    /// The disk's part of a change that was marked, with the turn at the disk:
    /// the entry, and its seal as far as the vault lets it, before the page says
    /// it. Never the log. What gives nothing and takes nothing keeps no other
    /// window waiting. The caller calls [`Gate::has_begun`] once it let go.
    fn to_disk(&self, marked: Marked) -> Begun {
        let Marked {
            change,
            taken,
            dropped,
            seen,
        } = marked;
        let click = if change.takes() {
            self.all_windows_for(&change, |_| self.take_at_click(&change))
        } else {
            self.take_at_click(&change)
        };
        Begun {
            change,
            taken,
            dropped,
            seen,
            click,
            refused: false,
        }
    }

    /// Finishes a change: logs it, and writes it down where it gives a
    /// right. May wait. The answer is that of the function of the change
    /// ([`UserChange`]); `true` for one that answers nothing. Changes are
    /// finished in the order they were begun.
    pub fn finish(&self, mut begun: Begun) -> bool {
        if begun.refused {
            return false;
        }
        // What is compared below is what every window wrote by now.
        self.seals().look_again();
        // A seal the vault did not let go at the click: tried once more
        // here, where waiting keeps nobody, and not only at the next
        // opening (finding E9 of the third review of 24 December 2026).
        if begun.click.seal_left && self.settle_seals() > 0 && self.seals_left() == 0 {
            begun.click.seal_left = false;
        }
        let click = &begun.click;
        let done = match &begun.change {
            UserChange::Isolated { pane, isolated } => {
                // The isolation holds already, and the click took the
                // switch and the sets of its session. Here what lived in
                // memory goes, and the log hears of it.
                if *isolated {
                    let _turn = self.switching();
                    if self.take_switch(*pane) || click.removed > 0 {
                        self.note_simple(*pane, false);
                    }
                    self.sets_taken(*pane, click);
                }
                true
            }
            // Off is whole since the click; the log hears of it below.
            UserChange::AutoMode { pane, site, on } => {
                *on && self.switch_auto_on(*pane, *site, begun.seen)
            }
            UserChange::AutoModeAllOff => true,
            // Off is whole since the click; the log hears of it below.
            UserChange::Open { on } => *on && self.switch_open_on(begun.seen),
            UserChange::SimpleCommands { pane, site, on } => {
                if *on {
                    self.switch_simple_on(*pane, *site, begun.seen)
                } else {
                    let _turn = self.switching();
                    if self.take_switch(*pane) || click.removed > 0 {
                        self.note_simple(*pane, false);
                    }
                    false
                }
            }
            UserChange::Developer(mode) => self.finish_developer(*mode, &begun),
            // `begin` made one of the mode of it.
            UserChange::DeveloperSwitch(..) => false,
            UserChange::PaneLevel { pane, highest } => {
                // Its own word is not in the way of what holds meanwhile:
                // where it raises the level nothing is taken.
                if let Some(number) = begun.taken {
                    let lowers = click.level_before.is_some_and(|before| *highest < before);
                    if !lowers {
                        self.state().taken.remove(&number);
                    }
                }
                self.finish_pane_level(*pane, *highest, &begun)
            }
            UserChange::PanePlace {
                pane,
                profile,
                session,
                new,
            } => {
                if *new {
                    self.session_begun(profile.clone(), session.clone());
                }
                self.set_pane_place(*pane, profile.clone(), session.clone());
                true
            }
            // Gone since the click, with its seal.
            UserChange::RuleRemoved(_) => click.removed > 0 && !click.failed && !click.seal_left,
            UserChange::PaneSet { pane, set, on } => {
                if *on {
                    self.switch_pane_set_on(*pane, set, begun.seen)
                } else {
                    self.finish_pane_set_off(*pane, set, click)
                }
            }
            UserChange::SetRemoved(id) => self.finish_set_removed(id, click),
            UserChange::SetRuleRemoved { set, .. } => self.finish_set_rule_removed(set, click),
            UserChange::BarRuleAdded { list, .. } => self.finish_bar_rule_added(list, click),
            UserChange::LocalHookAsks => self.finish_local_mode(click),
            UserChange::ClientRemoved(client) => self.finish_client_removed(client, click),
            UserChange::ClientLevel { client, highest } => {
                self.finish_client_level(client, *highest, begun.seen, click)
            }
            UserChange::ClientUnpinned(client) => self.finish_client_unpinned(client, begun.seen),
            UserChange::PaneForgotten(pane) => {
                if begun.dropped {
                    self.note_simple(*pane, false);
                }
                true
            }
        };
        // Whichever change ended auto mode of a pane, here its entry is made;
        // and where it ended the user's one switch, a level is taken again
        // that the user had taken before it.
        match &begun.change {
            UserChange::Open { .. } | UserChange::AutoModeAllOff => self.log_machine_takings(),
            _ => self.log_auto_ends(),
        }
        // What is written down now says it itself.
        if let Some(number) = begun.taken {
            self.state().taken.remove(&number);
        }
        let done = done || self.lowers_after_all(&begun);
        self.ring();
        done
    }

    /// A raise came to nothing because another window had raised the same level
    /// since, and by more: then what the user chose here is a lower one, and
    /// that always holds. So the smaller of two raises stands, whichever of the
    /// two came first, and the level is never above the user's last choice (L1
    /// of the review of `9f0e38b7`). `true` if it has the level they chose now.
    fn lowers_after_all(&self, begun: &Begun) -> bool {
        let (now, highest) = match &begun.change {
            UserChange::PaneLevel { pane, highest } => {
                (Some(self.level_as_written(*pane)), *highest)
            }
            UserChange::ClientLevel { client, highest } => {
                let now = self.client_to_change(client);
                (now.map(|now| now.highest), *highest)
            }
            _ => return false,
        };
        let was_a_raise = |before| highest > before;
        begun.click.level_before.is_some_and(was_a_raise)
            && now.is_some_and(|now| now > highest)
            && self.finish(self.begin(begun.change.clone()))
    }

    /// Whether no client may reach this pane right now: the user isolated
    /// it, or a seal keeps it from clients ([`Gate::withheld_panes`]). Both
    /// look the same to a client: a pane that does not exist.
    pub fn is_isolated(&self, pane: u64) -> bool {
        let (held, profile) = {
            let state = self.state();
            // Also where nothing kept can be read of it (`place`).
            if state.isolated.contains(&pane) || state.lacks(pane) {
                return true;
            }
            (
                state.held.get(&pane).cloned(),
                state.pane_profiles.get(&pane).cloned(),
            )
        };
        if held.is_none() && profile.is_none() {
            return false;
        }
        let reading = self.seals().reading();
        let store = self.store();
        let hides = |profile: String| self.standing(&reading, &profile).keeps_from_clients();
        held.is_some_and(|entry| !session_released(&reading, store.as_deref(), &entry))
            || profile.is_some_and(hides)
    }

    /// Whether the user isolated this pane, as the window shows it.
    pub fn isolated_by_user(&self, pane: u64) -> bool {
        self.state().isolated.contains(&pane)
    }

    /// Notes that the window brought this pane back from the remembered
    /// session in the entry `entry` (of kind `open_session`), which says it
    /// was not isolated. Until that entry carries its seal (or while there
    /// is no vault) the pane is kept from clients like an isolated one, and
    /// the window marks it as kept back until the vault is open. Only the
    /// window calls this, before the pane is reported to anybody.
    pub fn hold_pane(&self, pane: u64, entry: String) {
        self.state().held.insert(pane, entry);
        self.ring();
    }

    /// Notes the SSH profile of a pane on a host. Only the window calls
    /// this, before the pane is reported to anybody.
    pub fn set_pane_profile(&self, pane: u64, profile: String) {
        self.state().pane_profiles.insert(pane, profile);
        self.ring();
    }

    /// The panes a seal keeps from clients right now, and only those: a
    /// pane brought back from a remembered session whose entry does not
    /// carry its seal, or a pane whose profile counts as a server only
    /// because its seal is missing or cannot be checked. Not the panes the
    /// user isolated, nor those of a profile that says it is a server: the
    /// window marks these as what they are. Every one of them is reachable
    /// again the moment its seal reads, without a restart.
    pub fn withheld_panes(&self) -> BTreeSet<u64> {
        let (held, profiles) = {
            let state = self.state();
            (state.held.clone(), state.pane_profiles.clone())
        };
        if held.is_empty() && profiles.is_empty() {
            return BTreeSet::new();
        }
        let reading = self.seals().reading();
        let store = self.store();
        let mut withheld: BTreeSet<u64> = held
            .into_iter()
            .filter(|(_, entry)| !session_released(&reading, store.as_deref(), entry))
            .map(|(pane, _)| pane)
            .collect();
        let by_seal = |profile: &str| self.standing(&reading, profile).only_by_seal();
        withheld.extend(
            profiles
                .into_iter()
                .filter(|(_, profile)| by_seal(profile))
                .map(|(pane, _)| pane),
        );
        withheld
    }

    /// The panes kept from clients right now: those the user isolated and
    /// those a seal or a server keeps.
    fn hidden_panes(&self) -> place::Hidden {
        let (mut hidden, profiles) = {
            let state = self.state();
            (state.hidden(), state.pane_profiles.clone())
        };
        hidden.extend(self.withheld_panes());
        if !profiles.is_empty() {
            let reading = self.seals().reading();
            let hides = |profile: &str| self.standing(&reading, profile).keeps_from_clients();
            hidden.extend(
                profiles
                    .into_iter()
                    .filter(|(_, profile)| hides(profile))
                    .map(|(pane, _)| pane),
            );
        }
        hidden
    }

    /// The panes of the remembered session in the entry `entry`.
    pub fn panes_of_entry(&self, entry: &str) -> Vec<u64> {
        self.state()
            .held
            .iter()
            .filter(|(_, held)| held.as_str() == entry)
            .map(|(pane, _)| *pane)
            .collect()
    }

    /// A pane was closed: nothing about it is kept in memory. The entry of
    /// its switch is not touched here: the core says "closed" of every pane
    /// also when Mimir itself ends, and then the pane comes back with its
    /// session. That a pane ended for good only the window can say
    /// ([`Gate::end_switch`]).
    pub fn forget_pane(&self, pane: u64) {
        self.finish(self.begin(UserChange::PaneForgotten(pane)));
    }

    /// Takes everything about a closed pane out of the state. `true` if it
    /// had a switch that lived in memory.
    fn forget_in(state: &mut State, pane: u64) -> bool {
        state.sessions.remove(&pane);
        state.places.remove(&pane);
        state.own_levels.remove(&pane);
        state.own_sets.remove(&pane);
        state.isolated.remove(&pane);
        state.held.remove(&pane);
        state.pane_profiles.remove(&pane);
        state.pane_allowed.retain(|allowed| allowed.pane != pane);
        state.isolations.remove(&pane);
        state.client_panes.remove(&pane);
        // Auto mode lives for the pane, not for its session. Whoever closed
        // it, this is the way every closed pane goes.
        state.end_auto(pane, AutoEnd::Closed);
        state.forget_elsewhere(pane);
        let dropped = state.simple.remove(&pane).is_some();
        // A wait on it ends; one that begins just now does not start.
        state.closed.insert(pane);
        while state.closed.len() > CLOSED_KEPT {
            state.closed.pop_first();
        }
        dropped
    }

    /// Lets simple commands of `run_command` run without a question in a
    /// pane, or has them asked again, as the user switched it in the
    /// window. `site` says where the pane runs. Returns whether they run
    /// unasked in the pane afterwards.
    ///
    /// Switched on only for a pane that is not isolated and not closed,
    /// and for a pane on an SSH host only while the developer mode with its
    /// switch SSH is on; and only if the audit log takes the entry for it.
    /// Switching off always holds. Every change is in the audit log, as the
    /// user's in the window. Only the window calls this: there is no tool
    /// for it, and there must never be one.
    ///
    /// Where the session of the pane is known ([`Gate::set_pane_session`])
    /// the switch is an entry for that session, sealed at once where there
    /// is a vault; else it lives for this run only. While the vault cannot
    /// be opened for seals ([`Gate::rights_wait_for_vault`]) no switch
    /// holds and none can be switched on: nothing is written or logged.
    /// Switching off takes the entry away at once, whatever the vault
    /// says ([`Gate::begin`]).
    pub fn set_simple_commands(&self, pane: u64, site: PaneSite, on: bool) -> bool {
        self.finish(self.begin(UserChange::SimpleCommands { pane, site, on }))
    }

    /// Switches simple commands on in a pane, for a change that was begun
    /// when `seen` takings had been ([`Gate::gives`]).
    fn switch_simple_on(&self, pane: u64, site: PaneSite, seen: Seen) -> bool {
        let _turn = self.switching();
        if self.yes_waits_for_vault() {
            return false;
        }
        let was = self.simple_commands_unasked(pane);
        if matches!(self.may_switch_on(pane, site, false), SwitchOn::Refused) {
            self.pane_refuses(pane, site);
            return false;
        }
        // No switch without its entry in the log. It may keep this waiting,
        // so the state is not locked meanwhile: every check of every client
        // and the window itself would wait with it (finding S6).
        if !was && !self.is_logged(self.audit.record(&self.simple_entry(pane, true))) {
            return false;
        }
        // Looked at again, and set in the same look: an isolation or a
        // change of the developer mode may have come in between. Nor does
        // one that lives in memory go on if anything was taken away since.
        let may = self.gives(seen, |_| self.may_switch_on(pane, site, true));
        let (session, store) = match may.unwrap_or(SwitchOn::Refused) {
            SwitchOn::Refused => {
                // Unless the yes itself was void, and that was said.
                self.pane_refuses(pane, site);
                if !was {
                    self.note_simple(pane, false);
                }
                return false;
            }
            SwitchOn::InMemory => return true,
            SwitchOn::ForSession(session, store) => (session, store),
        };
        // An isolation or an end of the developer mode that comes now waits
        // for its turn and takes the entry away again; what counts is
        // looked up below.
        let kept = self.keep_switch(&store, &session, seen);
        if kept {
            self.state().simple.remove(&pane);
        }
        let on = self.simple_commands_unasked(pane);
        if !on && !kept {
            self.note_simple(pane, false);
        }
        on
    }

    /// Whether the switch of a pane may go on now, and where it is kept.
    /// With `set` a switch that lives in memory is on when this returns.
    fn may_switch_on(&self, pane: u64, site: PaneSite, set: bool) -> SwitchOn {
        // Whether the developer mode holds and what the seals keep back is
        // read before the state is looked at: never with the state locked.
        let ssh_free = self.developer().ssh_free();
        let withheld = self.withheld_panes();
        let mut state = self.state();
        let session = state.sessions.get(&pane).cloned();
        // A session that is known says itself where it runs.
        let site = session.as_ref().map_or(site, PaneSession::site);
        let may = !state.isolated.contains(&pane)
            && !state.lacks(pane)
            && !withheld.contains(&pane)
            && !state.closed.contains(&pane)
            && (site == PaneSite::Local || ssh_free);
        if !may {
            return SwitchOn::Refused;
        }
        let store = state.hosts.as_ref().map(|(store, _)| store.clone());
        match (session, store) {
            (Some(session), Some(store)) => SwitchOn::ForSession(session, store),
            _ => {
                if set {
                    state.simple.insert(pane, site);
                }
                SwitchOn::InMemory
            }
        }
    }

    /// The turn at the switches of panes, see the field of that name.
    fn switching(&self) -> MutexGuard<'_, ()> {
        self.switching
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes the switch of a session as on, and seals it where there is a
    /// vault. `true` if the entry counts now; else none was written. Called
    /// with the turn at the switches. Not written if the user took
    /// something away since `seen` ([`Gate::gives`]).
    fn keep_switch(&self, store: &Store, session: &PaneSession, seen: Seen) -> bool {
        let value = SwitchValue::on(session);
        let there = stored_switches(store, &Reading::Unsealed)
            .into_iter()
            .find(|(kept, _)| kept.is_for(session))
            .map(|(_, read)| read.id().to_owned());
        let Some(id) = self.stored(there.map_or_else(Store::new_id, Ok)) else {
            return false;
        };
        let written = self.gives(seen, |yes| {
            self.put_yes(yes, store, SWITCH_KIND, &id, &value)
        });
        let is_on = written == Some(true);
        if is_on {
            self.state().ended_switches.remove(&id);
        }
        is_on
    }

    /// Takes the switch of a pane away, from memory and with its entry.
    /// `true` if there was one, whether it held or not. Called with the
    /// turn at the switches.
    fn take_switch(&self, pane: u64) -> bool {
        let (was, session, store) = {
            let mut state = self.state();
            (
                state.simple.remove(&pane).is_some(),
                state.sessions.get(&pane).cloned(),
                state.hosts.as_ref().map(|(store, _)| store.clone()),
            )
        };
        let ended = match (session, store) {
            (Some(session), Some(store)) => self.end_switches(&store, |kept| {
                kept.names(session.profile.as_deref(), &session.session)
            }),
            _ => false,
        };
        was || ended
    }

    /// Ends every kept switch `ends` names, sealed or not: its seal goes,
    /// now or at the next opening of the vault in this run, and its entry
    /// leaves a deletion mark. `true` if there was one. Called with the
    /// turn at the switches.
    fn end_switches(&self, store: &Store, ends: impl Fn(&SwitchValue) -> bool) -> bool {
        let mut any = false;
        for (kept, read) in stored_switches(store, &Reading::Unsealed) {
            if ends(&kept) {
                any = true;
                self.end_entry(store, read.id());
            }
        }
        any
    }

    /// Ends one entry of [`SWITCH_KIND`]. One whose file cannot be deleted
    /// counts for nothing in this run all the same.
    fn end_entry(&self, store: &Store, id: &str) {
        self.seals().dropped(SWITCH_KIND, id);
        if store.delete(SWITCH_KIND, id).is_err() {
            self.state().ended_switches.insert(id.to_owned());
        }
    }

    /// Notes which session a pane shows and when tmux made that session, as
    /// the core found it on the host. From now on the switch kept for this
    /// very session is the pane's. One kept for an earlier session of the
    /// same name ends here: a switch never moves to another session. If the
    /// pane is isolated, the switch of its session ends as well.
    ///
    /// Only the window calls this, once it knows the session of a pane.
    pub fn set_pane_session(&self, pane: u64, session: PaneSession) {
        self.set_pane_place(pane, session.profile.clone(), session.session.clone());
        let _turn = self.switching();
        let (isolated, early, store, seen) = {
            let mut state = self.state();
            if state.closed.contains(&pane) {
                return;
            }
            state.sessions.insert(pane, session.clone());
            (
                state.isolated.contains(&pane),
                // Not one the user has just switched off again.
                state.simple.contains_key(&pane) && !state.takes_simple(pane),
                state.hosts.as_ref().map(|(store, _)| store.clone()),
                state.seen(),
            )
        };
        if let Some(store) = store {
            let ended = self.end_switches(&store, |kept| {
                kept.names(session.profile.as_deref(), &session.session)
                    && (isolated || !kept.is_for(&session))
            });
            if ended {
                self.note_simple(pane, false);
            }
            // The user switched it on before the session was known: it is
            // kept from now on, if it can be.
            if early
                && !isolated
                && !self.rights_wait_for_vault()
                && self.keep_switch(&store, &session, seen)
            {
                self.state().simple.remove(&pane);
            }
            self.settle_pane_sets(pane, &session, &store, isolated, seen);
        }
        self.ring();
    }

    /// The pane that showed this session is gone, and the session may run
    /// on: what the user had given it ends, its switch and the sets switched
    /// on in it. What they had restricted stays with the session, its highest
    /// level and the sets switched off in it: a client can let a pane go
    /// and open its session again ([`Gate::end_sets_given`]). Only the
    /// window calls this; it knows whether a pane was closed or Mimir itself
    /// ends, and whether another pane shows the session.
    pub fn end_switch(&self, pane: u64, profile: Option<&str>, session: &str) {
        let Some(store) = self.store() else {
            return;
        };
        let _turn = self.switching();
        if self.end_switches(&store, |kept| kept.names(profile, session)) {
            self.note_simple(pane, false);
        }
        self.end_sets_given(&store, profile, session);
    }

    /// Ends what is kept for sessions that are gone, at the start: `local`
    /// is every session on this machine, as tmux itself listed them, `hosts`
    /// every session (profile and name) on hosts that Mimir keeps; `None`
    /// where that list is not known to be complete, and then nothing of that
    /// side ends.
    ///
    /// The list of the hosts is Mimir's own, entries that anything may have
    /// kept from being written: it ends the switches, which give, and never
    /// a level or a choice of sets (findings H1 and N2 of the second review
    /// of 25 December 2026).
    pub fn end_gone_switches(&self, local: Option<&[String]>, hosts: Option<&[(String, String)]>) {
        self.end_gone_switches_as_of(self.clicked(), local, hosts);
    }

    /// The same for a list tmux was asked for some time ago: `asked` is from
    /// before that. What is forgotten with a session lifts what the user
    /// restricted in it, so nothing of that is if another window said no since,
    /// or without the turn of all windows; the next start asks again.
    pub fn end_gone_switches_as_of(
        &self,
        asked: Clicked,
        local: Option<&[String]>,
        hosts: Option<&[(String, String)]>,
    ) {
        let Some(store) = self.store() else {
            return;
        };
        let gone_here = |profile: &Option<String>, name: &String| {
            profile.is_none() && local.is_some_and(|local| !local.contains(name))
        };
        let gone = |profile: &Option<String>, name: &String| match profile {
            None => gone_here(profile, name),
            Some(profile) => hosts.is_some_and(|hosts| {
                !hosts
                    .iter()
                    .any(|(host, session)| host == profile && session == name)
            }),
        };
        let _turn = self.switching();
        self.end_switches(&store, |kept| gone(&kept.profile, &kept.session));
        self.end_pane_sets(&store, |_, sets| gone_here(&sets.profile, &sets.session));
        let Some(local) = local else {
            return;
        };
        let _kept = self.kept_turn();
        // What this window took since is about the sessions it shows, and those
        // are there.
        let seen = Seen {
            takes: self.state().takes,
            ..asked.seen
        };
        let _ = self.yes_in_turn(seen, |_| {
            self.end_levels(&store, |level| gone_here(&level.profile, &level.session));
            self.lift_gone(local, seen.elsewhere);
        });
    }

    /// Ends the switches of every pane and session on SSH hosts: the
    /// developer mode with its switch SSH went off, and they stay off when
    /// it comes back.
    fn end_ssh_switches(&self) {
        let _turn = self.switching();
        let (mut dropped, sessions, store) = {
            let mut state = self.state();
            let mut dropped = Vec::new();
            state.simple.retain(|pane, site| {
                let keep = *site == PaneSite::Local;
                if !keep {
                    dropped.push(*pane);
                }
                keep
            });
            (
                dropped,
                state.sessions.clone(),
                state.hosts.as_ref().map(|(store, _)| store.clone()),
            )
        };
        if let Some(store) = store {
            let kept = stored_switches(&store, &Reading::Unsealed);
            dropped.extend(
                sessions
                    .into_iter()
                    .filter(|(_, session)| session.profile.is_some())
                    .filter(|(_, session)| kept.iter().any(|(kept, _)| kept.is_for(session)))
                    .map(|(pane, _)| pane),
            );
            self.end_switches(&store, |kept| kept.profile.is_some());
        }
        for pane in dropped {
            self.note_simple(pane, false);
        }
        self.state().end_ssh_auto();
        self.log_auto_ends();
    }

    /// The panes whose switch is on, and where each runs: those of this run
    /// without a known session, and those whose session has an entry that
    /// counts under the seals. None while the vault is locked or its seals
    /// cannot be checked. Whether the pane may have it now is
    /// [`Gate::unasked_in`]'s to say.
    fn switched_on(&self) -> BTreeMap<u64, PaneSite> {
        let (mut on, sessions, ended, store) = {
            let state = self.state();
            (
                state.simple.clone(),
                state.sessions.clone(),
                state.ended_switches.clone(),
                state.hosts.as_ref().map(|(store, _)| store.clone()),
            )
        };
        let reading = self.seals().reading();
        if matches!(reading, Reading::Withheld(_)) {
            return BTreeMap::new();
        }
        let (false, Some(store)) = (sessions.is_empty(), store) else {
            return on;
        };
        let counting: Vec<SwitchValue> = stored_switches(&store, &reading)
            .into_iter()
            .filter(|(_, read)| read.counts() && !ended.contains(read.id()))
            .map(|(kept, _)| kept)
            .collect();
        for (pane, session) in sessions {
            if counting.iter().any(|kept| kept.is_for(&session)) {
                on.insert(pane, session.site());
            }
        }
        on
    }

    /// Whether simple commands run unasked in this pane right now.
    pub fn simple_commands_unasked(&self, pane: u64) -> bool {
        self.simple_commands_panes().contains(&pane)
    }

    /// The panes in which simple commands run unasked right now; never one
    /// that is kept from clients, for whichever of the three reasons
    /// ([`Gate::hidden_panes`], the one set every answer to a client uses):
    /// isolated by the user, held back by a seal, or on a profile that is a
    /// server as its entry stands now. The third was missing here until 24
    /// December 2026 (finding L6): `current_access` named a pane whose
    /// profile the user had made a server after switching.
    pub fn simple_commands_panes(&self) -> BTreeSet<u64> {
        let switched = self.switched_on();
        if switched.is_empty() {
            return BTreeSet::new();
        }
        let ssh_free = self.developer().ssh_free();
        let withheld = self.hidden_panes();
        let state = self.state();
        switched
            .into_iter()
            .filter(|(pane, site)| Self::unasked_in(&state, *pane, *site, ssh_free, &withheld))
            .map(|(pane, _)| pane)
            .collect()
    }

    /// The same as a client is told it: none while the approvals rest.
    fn unasked_for_clients(&self) -> BTreeSet<u64> {
        if self.standing_counts() {
            self.simple_commands_panes()
        } else {
            BTreeSet::new()
        }
    }

    /// What the user allowed for each pane ("for this pane"), sorted, for
    /// the page "AI". No tool is told which.
    ///
    /// While the approvals rest these are listed as well: they come back with
    /// them. What another window ended is not.
    pub fn pane_permissions(&self) -> BTreeMap<u64, Vec<PanePermission>> {
        let look = self.look_at_machine();
        if look.standing_counts() && !self.pane_permissions_count(&look) {
            return BTreeMap::new();
        }
        let state = self.state();
        let mut given: BTreeMap<u64, Vec<PanePermission>> = BTreeMap::new();
        for allowed in &state.pane_allowed {
            let permission = match &allowed.allows {
                InPane::Tool(name) => PanePermission::Tool((*name).to_owned()),
                InPane::Key(name) => PanePermission::Key((*name).to_owned()),
                InPane::Command(words) => PanePermission::Command(words.clone()),
            };
            let listed = given.entry(allowed.pane).or_default();
            // Two clients may have been allowed the same.
            if !listed.contains(&permission) {
                listed.push(permission);
            }
        }
        given
    }

    /// Takes away what the user allowed for a pane, as the user chose on
    /// the page "AI". Holds from the next call on. Only the window.
    pub fn drop_pane_permissions(&self, pane: u64) {
        let untold = {
            let mut state = self.state();
            state.pane_allowed.retain(|allowed| allowed.pane != pane);
            state.took_away()
        };
        self.tell(untold);
    }

    /// Whether the switch of a pane that is on counts in this state: the
    /// pane is neither isolated nor kept back by a seal (`withheld`), and a
    /// pane on an SSH host has the developer mode with its switch SSH
    /// (`ssh_free`, as [`Gate::developer`] says it holds). Looked at again
    /// on every call, although isolating and the developer mode drop it
    /// already.
    fn unasked_in(
        state: &State,
        pane: u64,
        site: PaneSite,
        ssh_free: bool,
        withheld: &place::Hidden,
    ) -> bool {
        !state.isolated.contains(&pane)
            && !state.lacks(pane)
            && !withheld.contains(&pane)
            && !state.takes_simple(pane)
            && (site == PaneSite::Local || ssh_free)
    }

    /// The entry for the user switching simple commands in a pane.
    fn simple_entry(&self, pane: u64, on: bool) -> AuditEntry {
        self.pane_entry(pane, if on { SIMPLE_ON } else { SIMPLE_OFF })
    }

    /// An entry for something the user set for a pane in the window, by its
    /// word (`crate::audit::PANE_ACTIONS`).
    fn pane_entry(&self, pane: u64, tool: &'static str) -> AuditEntry {
        AuditEntry {
            time: (self.clock)(),
            role: USER_ROLE,
            client: WINDOW.to_owned(),
            tool,
            level: None,
            pane: Some(pane),
            profile: None,
            key: None,
            size: None,
            address: None,
            allowed_by: None,
            named: false,
            outcome: AuditOutcome::Done,
            local_port: None,
            remote_port: None,
            ssh_key: None,
        }
    }

    /// For an entry about something that holds whether the log took it
    /// (`written`) or not: one it did not take is counted, and the window
    /// says so.
    fn or_missing(&self, written: bool) {
        if !written {
            self.audit.missing();
        }
    }

    /// Writes that simple commands in a pane are asked again. It holds
    /// whether the entry can be written or not.
    fn note_simple(&self, pane: u64, on: bool) {
        self.audit.record_or_count(&self.simple_entry(pane, on));
    }

    /// How long the user gets to answer a question; `CONFIRM_PATIENCE`
    /// unless it was set.
    pub fn confirm_patience(&self) -> Duration {
        self.state().patience
    }

    /// Gives the user this long to answer the questions asked from now on.
    /// Tests set it so that they need not wait.
    pub fn set_confirm_patience(&self, patience: Duration) {
        self.state().patience = patience;
    }

    /// From now on a client may say hello with the role `test`. Only the
    /// program calls this, and only for a run in test mode (started with
    /// `--test-socket`); tests of the gate call it for themselves. Without
    /// it the role is refused like one that is not known.
    pub fn admit_test_clients(&self) {
        self.state().test_clients = true;
    }

    /// Gives the gate the store the allowed hosts are kept in, and says
    /// where on disk they are (for the page that shows it). Without a
    /// store no host is allowed and "always" cannot be kept.
    ///
    /// The developer mode is read from it as the user left it, and off if
    /// the user wants it off after every start.
    pub fn use_store(&self, store: Arc<Store>, directory: std::path::PathBuf) {
        self.seals().limits_place(&store);
        self.client_nos.use_store(&store);
        let stored = stored_developer(&store);
        let chosen_preset = presets::chosen_at_start(&store);
        // A mode the user wants off after every start went off with the last
        // run, and the switches of panes on hosts with it.
        let went_off = stored
            .as_ref()
            .is_some_and(|(_, mode)| mode.on && mode.off_at_start);
        let mut state = self.state();
        state.hosts = Some((store, directory));
        // What lies beside the vault is known from here on: counted anew.
        state.noted = machine::Noted::default();
        state.chosen_preset = chosen_preset;
        state.developer = match stored {
            Some((_, mode)) if mode.off_at_start => DeveloperMode { on: false, ..mode },
            Some((_, mode)) => mode,
            None => DeveloperMode::default(),
        };
        drop(state);
        if went_off {
            self.end_ssh_switches();
        }
    }

    /// Gives the gate the seals of the run: where what grants rights is
    /// checked and sealed ([`crate::seal`]). Without a vault in them, or
    /// without this call, entries count as stored, as before seals.
    pub fn use_seals(&self, seals: Seals) {
        if let Some(store) = self.store() {
            seals.limits_place(&store);
        }
        {
            let mut state = self.state();
            state.seals = seals;
            // Nothing was counted by this register yet. Called once, at the
            // start, before anything of the user's.
            state.noted = machine::Noted::default();
        }
        self.ring();
        self.look_at_clients();
    }

    /// The seals of the run.
    fn seals(&self) -> Seals {
        self.state().seals.clone()
    }

    /// What can be said of the seals right now, for the page "AI".
    pub fn seal_state(&self) -> SealState {
        self.seals().state()
    }

    /// The store the rules are kept in, if there is one.
    fn store(&self) -> Option<Arc<Store>> {
        self.state().hosts.as_ref().map(|(store, _)| store.clone())
    }

    /// The developer mode as it holds right now (`docs/SPEC.md`, "Siegel
    /// über Einträge, die Rechte geben oder etwas verbergen"): without a
    /// vault as the user left it, and no more than its entry says by now; with
    /// the vault open only if its entry carries its seal and says the same;
    /// else, and while the vault is locked, off. The switches beside `on` are
    /// as the user left them.
    ///
    /// What the user has just switched off is off, also while that is not
    /// written down yet ([`Gate::begin`]).
    pub fn developer(&self) -> DeveloperMode {
        let mode = self.developer_as_sealed();
        self.state().left_of(mode)
    }

    fn developer_as_sealed(&self) -> DeveloperMode {
        let (mode, store, seals) = {
            let state = self.state();
            (
                state.developer,
                state.hosts.as_ref().map(|(store, _)| store.clone()),
                state.seals.clone(),
            )
        };
        if !mode.on {
            return mode;
        }
        let off = DeveloperMode { on: false, ..mode };
        let reading = seals.reading();
        let unsealed = matches!(reading, Reading::Unsealed);
        if matches!(reading, Reading::Withheld(_)) {
            return off;
        }
        let Some(store) = store else {
            // Nothing is kept anywhere, so there is no other window either.
            return if unsealed { mode } else { off };
        };
        // One read of its entry: the seal is checked over what is compared.
        // Also where there are no seals: another window may have switched it off
        // since this one read it (finding H1 of the review of 29 December 2026).
        let read = read_developer(&store, &reading);
        if !read.as_ref().is_some_and(|(_, stored)| stored.ssh_free()) {
            self.ssh_ended_elsewhere();
        }
        match read {
            Some((_, stored)) if unsealed => mode.at_most(stored),
            Some((read, stored)) if stored == mode && read.counts() => mode,
            _ => off,
        }
    }

    /// The developer mode or its switch SSH went off in another window, or its
    /// entry is gone. The switches of panes on hosts that live in the memory of
    /// this one end with it, and do not come back with the mode; those with an
    /// entry the other window ended ([`Gate::end_ssh_switches`]). A click of
    /// this window's own does that itself, with its word in the log.
    fn ssh_ended_elsewhere(&self) {
        let mut state = self.state();
        let is_ours = |taken: &Taken| matches!(taken, Taken::Developer { .. });
        if !state.taken.values().any(is_ours) {
            state.simple.retain(|_, site| *site == PaneSite::Local);
            // The other window says that the switch went off; that auto mode
            // of a pane ended with it only this one can say
            // ([`Gate::log_auto_ends`]).
            state.end_ssh_auto();
        }
    }

    /// Whether a change of an entry that grants rights has to wait for the
    /// vault: it is there and cannot be opened for seals right now. The
    /// window refuses such a change and says that the vault has to be open
    /// (`docs/SPEC.md`); nothing is written, so the restrictive reading is
    /// never kept as if it were the user's.
    pub fn rights_wait_for_vault(&self) -> bool {
        self.seal_state().waits_for_vault()
    }

    /// The switches of the developer mode as the page "AI" shows them, and
    /// as a change of the user's is compared with them.
    ///
    /// Where the seals can be checked, or there is no vault: the switches
    /// of the entry that counts, and the mode on only if this run has it on
    /// (one that goes off after every start is off). An entry that does not
    /// count says nothing of any switch: [`DeveloperMode::LEAST`], and the
    /// page lists it to be confirmed. So the page never sends, and nothing
    /// seals, a switch that was read from an entry nobody sealed (finding
    /// D8 of the review of 24 December 2026).
    ///
    /// Nor does an entry that is gone say anything: a mode this run read
    /// from a file is nobody's word once the file is deleted (finding E1 of
    /// the third review of 24 December 2026). Everything is off then, as
    /// where there never was one.
    ///
    /// While the seals cannot be checked nothing can be told: the switches
    /// as the stored entry has them, and the page says beside them that
    /// they do not hold. All that can be done with them then is to switch
    /// off, and that writes the least there is (`at_click`).
    pub fn developer_switches(&self) -> DeveloperMode {
        let (mode, store, seals) = {
            let state = self.state();
            (
                state.developer,
                state.hosts.as_ref().map(|(store, _)| store.clone()),
                state.seals.clone(),
            )
        };
        let reading = match seals.reading() {
            Reading::Withheld(_) => return mode,
            reading => reading,
        };
        let Some(store) = store else {
            return mode;
        };
        match read_developer(&store, &reading) {
            None => DeveloperMode::default(),
            Some((read, stored)) if read.counts() => DeveloperMode {
                on: mode.on && stored.on,
                ..stored
            },
            Some(_) => DeveloperMode::LEAST,
        }
    }

    /// Switches the developer mode as the user did on the page "AI". It
    /// holds from the next check on, also for a call whose question
    /// stands, and is kept in the store. Every switch that changed is in
    /// the audit log. `false` if it could not be kept, logged or sealed.
    ///
    /// What it switches off is off when the click returns, in the store as
    /// well, whatever the vault says ([`Gate::begin`]). What it switches on
    /// waits for the log and needs the vault where there is one: while the
    /// vault cannot be opened for seals ([`Gate::rights_wait_for_vault`])
    /// nothing goes on, and the answer is `false`. Only the window calls
    /// this: there is no tool for it, and there must never be one.
    pub fn set_developer(&self, mode: DeveloperMode) -> bool {
        self.finish(self.begin(UserChange::Developer(mode)))
    }

    /// Seals a new entry the user just wrote in the window that holds
    /// while the vault is locked as well (an own pattern, which only makes
    /// the gate stricter): now if the seals can be written, else at the
    /// next opening in this run ([`Seals::after_write`]), over `written` as
    /// the window wrote it and only if the store still holds it then. So
    /// nothing the user adds in the window goes without its seal because
    /// of when it was done (finding L2 of the third review).
    ///
    /// Only for what holds unsealed: a rule or the developer mode is
    /// refused while the vault is locked instead, and must never get its
    /// seal later behind the user's back ([`Gate::seal_yes`]).
    fn sealed_now_or_at_opening<T: Serialize>(
        &self,
        store: &Arc<Store>,
        kind: &str,
        id: &str,
        written: &T,
    ) -> bool {
        if self.seal_no(kind, id, written) {
            return true;
        }
        let seals = self.seals();
        // Also a lock between the question above and the seal: the
        // reading now says whether it waits.
        if let Reading::Withheld(_) = seals.reading() {
            if let Ok(content) = serde_json::to_value(written) {
                seals.after_write(store, kind, id, None, Some(&content), true, true);
            }
        }
        false
    }

    /// Deletes an entry the user takes away in the window, and its seal:
    /// the seal first, and the entry only if the seal is gone. A seal that
    /// stayed behind a deleted entry would make a copy put back count
    /// again (finding L3 of the third review). `true` if the entry was
    /// there and is gone now.
    fn delete_with_seal(&self, store: &Store, kind: &str, id: &str) -> bool {
        if !self.seals().unseal(kind, id) {
            return false;
        }
        store.delete(kind, id).unwrap_or(false)
    }

    /// Where the rules are kept on disk, if they are kept.
    pub fn rules_place(&self) -> Option<std::path::PathBuf> {
        self.state()
            .hosts
            .as_ref()
            .map(|(_, directory)| directory.join(RULE_KIND))
    }

    /// The rules, sorted. Read from the disk every time, so that a rule
    /// that was removed holds no longer at once. An entry that is no rule
    /// that can be (nonsense, a tool that may not be allowed for good, a
    /// host not in the form of one) is left out and allows nothing.
    ///
    /// Where there is a vault only a rule whose entry carries its seal
    /// counts, and none while the vault is locked ([`crate::seal`]). The
    /// others are on the page "AI" for the user to confirm
    /// ([`Gate::unconfirmed`]). Without a vault every stored rule counts.
    ///
    /// Each entry is read once, and the rule that counts is parsed from the
    /// very value its seal was checked over ([`Verified`]).
    pub fn rules(&self) -> Vec<Rule> {
        let Some(store) = self.store() else {
            return Vec::new();
        };
        stored_rules(&store, &self.seals().reading())
            .into_iter()
            .filter(|(_, read)| read.counts())
            .map(|(rule, _)| rule)
            // One the user has just removed allows nothing any more.
            .filter(|rule| !self.state().takes_rule(&rule.id))
            .collect()
    }

    /// The rules as the page "AI" lists them: those that count, and while
    /// the vault is locked those the user left, which the page says do not
    /// count until it is open. A rule without its seal in an open vault is
    /// not among them: it is listed with the entries to confirm.
    pub fn rules_as_left(&self) -> Vec<Rule> {
        match self.seals().reading() {
            reading @ Reading::Withheld(_) => self
                .store()
                .map(|store| {
                    stored_rules(&store, &reading)
                        .into_iter()
                        .map(|(rule, _)| rule)
                        .collect()
                })
                .unwrap_or_default(),
            _ => self.rules(),
        }
    }

    /// The allowed hosts: the rules that allow a host.
    pub fn open_hosts(&self) -> Vec<Rule> {
        self.rules()
            .into_iter()
            .filter(|rule| matches!(rule.allows, Allows::Host(_)))
            .collect()
    }

    /// Adds a rule as an entry of its own. `true` if it holds afterwards.
    /// A host is written in lower case here, whatever the caller wrote.
    /// Only the window calls this, and the gate after the user's answer
    /// "always": there is no tool for it, and there must never be one.
    ///
    /// Sealed at once where there is a vault. While it cannot be opened for
    /// seals nothing is written and the answer is `false`: the call the
    /// user answered "always" runs once, and the window does not offer
    /// "always" then ([`Gate::rights_wait_for_vault`]).
    pub fn add_rule(&self, allows: &Allows) -> bool {
        self.add_rule_at(self.clicked(), allows)
    }

    /// [`Gate::add_rule`] for an answer given at `clicked`: nothing is
    /// written if the user took anything away since ([`Gate::gives`];
    /// finding M3 of the review of 26 December 2026).
    pub fn add_rule_at(&self, clicked: Clicked, allows: &Allows) -> bool {
        if self.yes_waits_for_vault() {
            return false;
        }
        let allows = match allows {
            Allows::Host(host) => Allows::Host(host.to_ascii_lowercase()),
            other => other.clone(),
        };
        let value = RuleValue::of(&allows);
        if value.allows().as_ref() != Some(&allows) {
            return false;
        }
        if self.rules().iter().any(|rule| rule.allows == allows) {
            return true;
        }
        let Some(store) = self.store() else {
            return self.no_yes(VoidReason::NoPlace);
        };
        let Ok(id) = Store::new_id() else {
            return false;
        };
        // The user's word in the window: sealed now where there is a vault.
        self.gives(clicked.seen, |yes| {
            self.put_yes(yes, &store, RULE_KIND, &id, &value)
        }) == Some(true)
    }

    /// The user's own dangerous patterns as they hold, read from the disk
    /// every time ([`read_patterns`]). An entry that is not a pattern that
    /// can be is left out.
    pub fn own_patterns(&self) -> Vec<OwnPattern> {
        self.pattern_reading().patterns
    }

    /// The user's own patterns and whether it can be said which hold.
    ///
    /// Without a place for data there are none and nothing is in doubt.
    /// With a place that does not open (`place`) there may be patterns
    /// nobody can read: everything is in doubt, and every command asks.
    pub fn pattern_reading(&self) -> PatternReading {
        let Some(store) = self.store() else {
            return PatternReading {
                patterns: Vec::new(),
                doubtful: self.data_unusable(),
            };
        };
        read_patterns(&store, &self.seals())
    }

    /// Where the user's own patterns are kept on disk, if they are kept.
    pub fn patterns_place(&self) -> Option<std::path::PathBuf> {
        self.state()
            .hosts
            .as_ref()
            .map(|(_, directory)| directory.join(DANGER_KIND))
    }

    /// Adds an own dangerous pattern. `true` if it holds afterwards. Only
    /// the window calls this: a pattern only ever makes the gate stricter,
    /// and still no tool may change what the gate judges by.
    ///
    /// A pattern holds sealed or not, so it can be added while the vault
    /// is locked too; its seal is made at the next opening in this run.
    /// Its seal keeps its words, so that a removal outside the window can
    /// be told from the user's.
    ///
    /// It is a "no" like every other, also where the pattern is there already:
    /// an older yes to its removal, here or in another window, is void.
    pub fn add_own_pattern(&self, words: &[String]) -> bool {
        if !command::is_pattern_words(words) {
            return false;
        }
        self.say_no();
        let _turn = self.kept_turn();
        self.all_windows(|alone| {
            // Without the turn another window may be removing the one that is
            // there: then this word gets an entry of its own.
            let is_there = self.own_patterns().iter().any(|own| own.words == words);
            if is_there && alone.is_some() {
                return true;
            }
            let Some(store) = self.store() else {
                return false;
            };
            let Ok(id) = Store::new_id() else {
                return false;
            };
            let value = PatternValue {
                words: words.to_vec(),
            };
            if store.put(DANGER_KIND, &id, &value).is_err() {
                return false;
            }
            // Sealed now, or at the next opening of the vault in this run.
            let _ = self.sealed_now_or_at_opening(&store, DANGER_KIND, &id, &value);
            true
        })
    }

    /// Removes an own pattern by the id of its entry. Only the window.
    ///
    /// Its seal goes with it, which is what makes the removal hold where
    /// there is a vault. While the vault cannot be opened for seals nothing
    /// is removed: `false` ([`Gate::rights_wait_for_vault`]).
    pub fn remove_own_pattern(&self, id: &str) -> bool {
        self.remove_own_pattern_at(self.clicked(), id)
    }

    /// The same for a click at `clicked`. It gives, for the pattern only ever
    /// made the gate stricter: nothing is removed if the user took anything
    /// away since, or added a pattern ([`Gate::gives`]).
    pub fn remove_own_pattern_at(&self, clicked: Clicked, id: &str) -> bool {
        self.gives(clicked.seen, |yes| self.drop_own_pattern(yes, id)) == Some(true)
    }

    /// The write of it, for who has the turn. A pattern that is added again
    /// meanwhile has an entry of its own ([`Gate::add_own_pattern`]).
    fn drop_own_pattern(&self, yes: Yes<'_>, id: &str) -> bool {
        if self.rights_wait_for_vault() {
            return false;
        }
        self.store()
            .is_some_and(|store| self.end_yes_with_seal(yes, &store, DANGER_KIND, id))
    }

    /// Allows links to a host for good: [`Gate::add_rule`].
    pub fn allow_open_host(&self, host: &str) -> bool {
        self.add_rule(&Allows::Host(host.to_owned()))
    }

    /// Removes a rule by the id of its entry; the entry stays as a mark that
    /// it was deleted. Takes effect at once. `true` if a rule was removed.
    /// Only the window calls this.
    ///
    /// The entry goes at the click, whatever the vault says
    /// ([`Gate::begin`]): its seal first where the vault is open, so that a
    /// copy of the file put back allows nothing. While the vault is locked
    /// the seal goes at its next opening, in this run or a later one
    /// ([`Gate::settle_seals`]); a rule without its entry allows nothing
    /// meanwhile.
    pub fn remove_rule(&self, id: &str) -> bool {
        self.finish(self.begin(UserChange::RuleRemoved(id.to_owned())))
    }

    /// Every entry that would grant a right or hide less than the
    /// restrictive reading if it were trusted, and does not carry its seal,
    /// for the page "AI" (`docs/SPEC.md`, "Siegel über Einträge, die Rechte
    /// geben oder etwas verbergen"): rules, the developer mode switched on,
    /// profiles that are no server, remembered sessions that are not
    /// isolated, and the user's patterns that are not sealed or whose
    /// removal was not the user's. Each with everything its seal would
    /// vouch for, from one read of its entry ([`Unconfirmed::content`]).
    /// While the vault is open, and without one the entries that wait since
    /// a missing vault was said to be gone ([`Reading::Held`]): otherwise
    /// nothing can be told, and the list is empty ([`Gate::seal_state`] says why).
    pub fn unconfirmed(&self) -> Vec<Unconfirmed> {
        let Some(store) = self.store() else {
            return Vec::new();
        };
        let reading = self.seals().reading();
        if !matches!(reading, Reading::Open(_) | Reading::Held(_)) {
            return Vec::new();
        }
        self.unconfirmed_under(&store, &reading)
    }

    /// [`Gate::unconfirmed`] under this reading of the seals: every entry
    /// that does not count under it, with the words the page shows.
    fn unconfirmed_under(&self, store: &Arc<Store>, reading: &Reading) -> Vec<Unconfirmed> {
        let (store, reading) = (store.clone(), reading.clone());
        let mut found = Vec::new();
        for (rule, read) in stored_rules(&store, &reading) {
            if !read.counts() {
                let what = match &rule.allows {
                    Allows::Tool(name) => name.clone(),
                    Allows::Host(host) => host.clone(),
                    Allows::Command(words) => words.join(" "),
                };
                found.push(Unconfirmed::of(
                    SealedKind::Rule,
                    rule.id,
                    what,
                    read.shown_only(),
                ));
            }
        }
        if let Some((read, mode)) = read_developer(&store, &reading) {
            if mode.on && !read.counts() {
                let what = if mode.ssh { "ssh" } else { "" };
                found.push(Unconfirmed::of(
                    SealedKind::Developer,
                    read.id().to_owned(),
                    what.to_owned(),
                    read.shown_only(),
                ));
            }
        }
        let ended = self.state().ended_switches.clone();
        found.extend(
            stored_switches(&store, &reading)
                .into_iter()
                .filter(|(_, read)| !read.counts() && !ended.contains(read.id()))
                .map(|(kept, read)| {
                    Unconfirmed::of(
                        SealedKind::PaneSwitch,
                        read.id().to_owned(),
                        kept.session,
                        read.shown_only(),
                    )
                }),
        );
        found.extend(sets::unconfirmed_sets(&store, &reading));
        found.extend(presets::unconfirmed_presets(&store, &reading));
        let seals = self.seals();
        found.extend(local_mode::unconfirmed_local_mode(&store, &reading, &seals));
        found.extend(unconfirmed_profiles(&store, &reading));
        let removed = removed_sessions(&store, &reading);
        found.extend(
            unconfirmed_sessions(&store, &reading)
                .into_iter()
                // One whose seal says isolated is named once, as removed.
                .filter(|entry| !removed.iter().any(|gone| gone.id == entry.id)),
        );
        found.extend(removed.into_iter().map(RemovedSession::listed));
        if let Reading::Open(opened) = &reading {
            found.extend(unconfirmed_patterns(&store, opened));
            let shown: BTreeSet<SessionPlace> = self.state().places.values().cloned().collect();
            let register = self.kept_register();
            found.extend(unconfirmed_levels(
                &store,
                &reading,
                opened,
                &shown,
                register.as_deref(),
            ));
            found.extend(bars::unconfirmed_bars(&store, &reading, opened));
        }
        found
    }

    /// The names of the remembered sessions whose seal says they are
    /// isolated while their entry is gone or says something else
    /// ([`isolated_by_seal`]): the window isolates a pane that shows one,
    /// and keeps one without a pane from clients.
    pub fn isolated_by_seal(&self) -> IsolatedBySeal {
        match self.store() {
            Some(store) => isolated_by_seal(&self.seals(), &store),
            // What is kept cannot be read: no session without a pane is
            // named to a client (`place`).
            None if self.data_unusable() => IsolatedBySeal::Unknown,
            None => IsolatedBySeal::default(),
        }
    }

    /// The ids of the remembered sessions whose entry says they are not
    /// isolated and may reach clients right now: without a vault every one
    /// (as before seals), with the vault open those whose entry carries
    /// its seal, else none. The window keeps a session it holds
    /// (`hold_pane`) from clients until its entry is among them (the third
    /// review, M5).
    pub fn released_sessions(&self) -> BTreeSet<String> {
        let Some(store) = self.store() else {
            return BTreeSet::new();
        };
        let reading = self.seals().reading();
        let Ok(listing) = store.list::<serde_json::Value>(seal::SESSION_KIND) else {
            return BTreeSet::new();
        };
        listing
            .live()
            .filter(|entry| session_released(&reading, Some(store.as_ref()), &entry.id))
            .map(|entry| entry.id.clone())
            .collect()
    }

    /// Seals an entry the page "AI" lists, as the user confirmed it there:
    /// it counts from now on, a pane it kept back is reachable at once.
    /// Only the window calls this, and only with the entry the user saw
    /// and pressed: there is no tool for it, and there must never be one.
    ///
    /// What is sealed is what the user saw (finding M2 of the third
    /// review): the entry is read again, and only if the page lists it now
    /// with the very content of `shown` is that content sealed, not what
    /// the store holds a moment later. If the file changed in between,
    /// nothing is done, and the page shows it anew. `false`, and nothing
    /// done, if the vault is not open, the entry is not listed as shown, the
    /// bar list it names does not stand ([`NamedList`]) or the audit log does
    /// not take the entry for it.
    ///
    /// Not sealed either if the user took something away since `clicked`
    /// (finding E6 of the third review of 24 December 2026).
    pub fn confirm(&self, clicked: Clicked, shown: &Unconfirmed) -> bool {
        let Some(store) = self.store() else {
            return self.no_yes(VoidReason::NoPlace);
        };
        let Some(now) = self
            .unconfirmed()
            .into_iter()
            .find(|entry| entry.kind == shown.kind && entry.id == shown.id)
        else {
            // Nothing is listed while the vault has to be opened first.
            return !self.yes_waits_for_vault() && self.no_yes(VoidReason::Changed);
        };
        if now.content != shown.content || !now.may_be_confirmed() {
            return self.no_yes(VoidReason::Changed);
        }
        // An entry that names a bar list is confirmed only while that list
        // carries its seal, with the same content when the page showed it, now
        // and when this one gets its own.
        let list = self
            .list_in_force_of(&store, &now.content)
            .filter(|list| list.is_as_shown(shown.list_says.as_ref()));
        let Some(list) = list else {
            return self.no_yes(VoidReason::Changed);
        };
        if !self.note_user(SEAL_CONFIRMED) {
            return false;
        }
        // What a yes switches on stands in the log like every other way to
        // switch it on, and nothing is sealed without that.
        if now.kind == SealedKind::PaneSets && !self.note_sets_confirmed(&now.content) {
            return false;
        }
        if now.kind == SealedKind::LocalHookMode && !self.note_local_mode_confirmed(&now.content) {
            return false;
        }
        if now.kind == SealedKind::Preset && !self.note_preset(PRESET_CONFIRMED, &now.id) {
            return false;
        }
        let seals = self.seals();
        let id = now.id.as_str();
        let sealed = |yes: Yes<'_>, kind: &str| self.seal_yes(yes, kind, id, &now.content);
        let seal = |yes: Yes<'_>| match now.kind {
            _ if !self.still_in_force(&store, &list) => self.no_yes(VoidReason::Changed),
            // Refused above.
            SealedKind::PaneSetsUnread => false,
            SealedKind::Rule => sealed(yes, RULE_KIND),
            SealedKind::Developer => sealed(yes, DEVELOPER_KIND),
            SealedKind::PaneSwitch => sealed(yes, SWITCH_KIND),
            SealedKind::Profile | SealedKind::ProfileOlderSeal | SealedKind::ProfilePartSeal => {
                sealed(yes, seal::PROFILE_KIND)
            }
            SealedKind::Session => sealed(yes, seal::SESSION_KIND),
            // The user says the change was theirs: an entry that is there
            // is sealed as the page showed it (one that is not isolated is
            // listed as such afterwards if it needs more), one that is gone
            // (shown without a content) loses its seal, and with it the
            // isolation its seal held.
            SealedKind::SessionRemoved => {
                if now.content.is_null() {
                    seals.unseal(seal::SESSION_KIND, id)
                } else {
                    sealed(yes, seal::SESSION_KIND)
                }
            }
            SealedKind::Pattern => sealed(yes, DANGER_KIND),
            // The user says the removal was theirs: the seal goes, and with
            // it the words that held.
            SealedKind::PatternRemoved => {
                let _ = store.delete(DANGER_KIND, id);
                seals.unseal(DANGER_KIND, id)
            }
            SealedKind::PaneLevel => self.confirm_level_note(&store, id, &now.content),
            SealedKind::ApprovalSet => sealed(yes, SET_KIND),
            // It applies nothing: the comparison and the yes come after.
            SealedKind::Preset => sealed(yes, PRESET_KIND),
            SealedKind::PaneSets => {
                self.keep_choice_of_other_session(&store, id, &now.content)
                    && sealed(yes, PANE_SETS_KIND)
                    && self.lift_confirmed_sets(&now.content, yes)
            }
            SealedKind::BarList => sealed(yes, BAR_KIND),
            SealedKind::LocalHookMode => limits::list_of_mode(&now.content).is_some_and(|list| {
                let seal = || sealed(yes, LOCAL_MODE_KIND);
                self.confirm_local_mode(yes, &store, id, list.as_deref(), seal)
            }),
            // The user says the change was theirs: the entry as the page
            // showed it is sealed, or the seal of one that is gone goes.
            SealedKind::PaneLevelRemoved => {
                if now.content.is_null() {
                    seals.unseal(PANE_LEVEL_KIND, id)
                } else {
                    sealed(yes, PANE_LEVEL_KIND)
                }
            }
            SealedKind::BarListRemoved => {
                if now.content.is_null() {
                    // The register last: it bars on where the seal stays.
                    seals.unseal(BAR_KIND, id) && self.lift_bar_list(id, yes)
                } else {
                    sealed(yes, BAR_KIND)
                }
            }
        };
        let done = self.gives(clicked.seen, |yes| {
            let done = seal(yes);
            if done && now.kind == SealedKind::Developer {
                // What the user confirmed is what holds now, once it has its
                // seal, and in the same step.
                if let Ok(mode) = serde_json::from_value::<DeveloperMode>(now.content.clone()) {
                    self.state().developer = mode;
                }
            }
            done
        }) == Some(true);
        if !done {
            // Where nothing before it said why.
            self.seal_is_missing();
            // The log said that it goes on, and it did not.
            match now.kind {
                SealedKind::PaneSets => self.note_sets_not_confirmed(&now.content),
                SealedKind::LocalHookMode => self.note_only_bar_not_given(),
                _ => {}
            }
        }
        self.ring();
        done
    }

    /// Takes away an entry the page "AI" lists, as the user chose there: a
    /// rule or a profile is deleted, the developer mode is switched off, a
    /// remembered session is marked isolated (its pane stays open, and the
    /// window isolates it: [`Gate::panes_of_entry`]), a pattern nobody
    /// sealed is removed, and a pattern whose removal was not the user's is
    /// put back. What stays is sealed as the user's word. Only the window
    /// calls this; there is no tool for it.
    ///
    /// Taking a right away is done to the entry the page lists, whatever it
    /// says by now. What gives something back ([`gives_when_discarded`]: what
    /// a seal kept goes over an entry that may hold more, or a pattern, a
    /// level or a bar list goes) is a gift like the others (finding M3 of the
    /// review of 25 December 2026): only while the entry says what the page
    /// showed, also at the moment of the write, and not if the user took
    /// something away since `clicked`.
    ///
    /// An entry that is not listed any more because a yes of the user's to the
    /// same row was carried out first is taken away all the same: the later
    /// word holds (finding M1.3 of the review of the fixes of that day).
    pub fn discard(&self, clicked: Clicked, shown: &Unconfirmed) -> bool {
        let Some(store) = self.store() else {
            return false;
        };
        let (kind, id) = (shown.kind, shown.id.as_str());
        let as_shown = || {
            self.listed(kind, id)
                .is_some_and(|now| now.content == shown.content)
        };
        let may = if gives_when_discarded(kind) {
            as_shown()
        } else {
            self.listed(kind, id).is_some() || shown.is_still_said(&store)
        };
        if !may || !self.note_user(SEAL_DISCARDED) {
            return false;
        }
        let seals = self.seals();
        // The log may have kept this waiting: the entry is looked at once more
        // in the one step with the write.
        let given = |write: &dyn Fn(Yes<'_>) -> bool| {
            self.gives(clicked.seen, |yes| as_shown() && write(yes)) == Some(true)
        };
        // What the seal of the entry keeps goes back into the store, read in
        // the one step with the write.
        let put_back = |stored_kind: &str| {
            given(&|yes| {
                let kept = match seals.reading() {
                    Reading::Open(opened) => opened.kept_of(stored_kind, id),
                    _ => None,
                };
                kept.is_some_and(|value| self.place_yes(yes, &store, stored_kind, id, &value))
            })
        };
        let done = match kind {
            SealedKind::Rule => self.remove_rule(id),
            SealedKind::Developer => {
                let off = DeveloperMode {
                    on: false,
                    ..self.developer_switches()
                };
                self.state().developer = off;
                self.end_ssh_switches();
                // Not in the middle of a yes to it.
                let _turn = self.kept_turn();
                self.all_windows(|_| {
                    store.put(DEVELOPER_KIND, id, &off).is_ok()
                        && self.seal_no(DEVELOPER_KIND, id, &off)
                })
            }
            SealedKind::PaneSwitch => self.delete_with_seal(&store, SWITCH_KIND, id),
            SealedKind::Profile | SealedKind::ProfileOlderSeal | SealedKind::ProfilePartSeal => {
                self.delete_with_seal(&store, seal::PROFILE_KIND, id)
            }
            // Kept isolated: the entry is written back as its seal keeps
            // it (with what else the entry that is there says), and that
            // very value is sealed as the user's word.
            SealedKind::SessionRemoved => {
                let kept = match seals.reading() {
                    Reading::Open(opened) => opened
                        .kept(seal::SESSION_KIND)
                        .into_iter()
                        .find(|(known, _)| known == id)
                        .map(|(_, value)| value),
                    _ => None,
                };
                match kept {
                    Some(serde_json::Value::Object(kept)) => {
                        let mut fields = match live_value(&store, seal::SESSION_KIND, id) {
                            Some(serde_json::Value::Object(fields)) => fields,
                            _ => serde_json::Map::new(),
                        };
                        // The sealed fields as the seal keeps them; a
                        // field beside them (where the shell worked) as
                        // the entry that is there says.
                        fields.extend(kept);
                        fields.insert("isolated".to_owned(), serde_json::Value::Bool(true));
                        let written = serde_json::Value::Object(fields);
                        store.put(seal::SESSION_KIND, id, &written).is_ok()
                            && seals.seal_written(seal::SESSION_KIND, id, &written)
                    }
                    _ => false,
                }
            }
            // Not deleted: the window would write a pane that is still open
            // anew. Isolated instead, which grants nothing.
            SealedKind::Session => match store.get::<serde_json::Value>(seal::SESSION_KIND, id) {
                Ok(Some(entry)) => match entry.value {
                    Some(serde_json::Value::Object(mut fields)) => {
                        fields.insert("isolated".to_owned(), serde_json::Value::Bool(true));
                        let isolated = serde_json::Value::Object(fields);
                        store.put(seal::SESSION_KIND, id, &isolated).is_ok()
                            && seals.seal_written(seal::SESSION_KIND, id, &isolated)
                    }
                    _ => false,
                },
                _ => false,
            },
            SealedKind::Pattern => given(&|yes| self.drop_own_pattern(yes, id)),
            // Kept: the words its seal keeps go back into the store, under
            // its id, and its seal stays as it was.
            SealedKind::PatternRemoved => put_back(DANGER_KIND),
            SealedKind::PaneLevel => {
                given(&|yes| self.end_yes_with_seal(yes, &store, PANE_LEVEL_KIND, id))
            }
            SealedKind::ApprovalSet => self.delete_with_seal(&store, SET_KIND, id),
            SealedKind::Preset => self.remove_preset(id),
            SealedKind::PaneSets => self.discard_pane_sets(&store, shown, clicked),
            // The entry alone: a seal under its id says whose choice it
            // keeps, and that one holds on.
            SealedKind::PaneSetsUnread => {
                given(&|_| store.delete_unread(PANE_SETS_KIND, id).is_ok())
            }
            // Kept: what its seal keeps goes back into the store.
            SealedKind::PaneLevelRemoved => put_back(PANE_LEVEL_KIND),
            SealedKind::BarList => given(&|yes| {
                self.end_yes_with_seal(yes, &store, BAR_KIND, id) && self.lift_bar_list(id, yes)
            }),
            // Every entry of the mode, as the choice on the page "Hooks" does
            // it: an older one with its seal would hold again behind the one
            // that goes.
            SealedKind::LocalHookMode => self.finish(self.begin(UserChange::LocalHookAsks)),
            SealedKind::BarListRemoved => put_back(BAR_KIND),
        };
        self.ring();
        done
    }

    /// The entry as the page would list it right now, if it lists it so:
    /// what the user pressed is what the gate does, and nothing else.
    fn listed(&self, kind: SealedKind, id: &str) -> Option<Unconfirmed> {
        self.unconfirmed()
            .into_iter()
            .find(|entry| entry.kind == kind && entry.id == id)
    }

    /// Writes an entry of the user's in the window, with nothing beside its
    /// word. `false` if the log does not take it.
    fn note_user(&self, tool: &'static str) -> bool {
        let entry = AuditEntry {
            time: (self.clock)(),
            role: USER_ROLE,
            client: WINDOW.to_owned(),
            tool,
            level: None,
            pane: None,
            profile: None,
            key: None,
            size: None,
            address: None,
            allowed_by: None,
            named: false,
            outcome: AuditOutcome::Done,
            local_port: None,
            remote_port: None,
            ssh_key: None,
        };
        self.is_logged(self.audit.record(&entry))
    }

    /// Gives the hosts this long to say their remotes; tests set it so that
    /// they need not wait.
    pub fn set_remotes_patience(&self, patience: Duration) {
        self.state().remotes_patience = patience;
    }

    /// The guide every client gets in `Welcome`. It belongs to this version
    /// of Mimir and nobody can change it at run time.
    pub fn guide() -> &'static str {
        GUIDE
    }

    /// The state, for one look or one change. The lock is never kept across
    /// an await. Each change under it is a single step, so a lock that was
    /// poisoned still holds a whole state.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The panes that are isolated at this moment.
    fn isolated(&self) -> place::Hidden {
        self.hidden_panes()
    }

    fn entry(&self, record: &Record, outcome: AuditOutcome) -> AuditEntry {
        AuditEntry {
            time: (self.clock)(),
            role: record.client.role.name(),
            client: record.client.name.clone(),
            tool: record.tool,
            level: Some(record.level),
            pane: record.pane,
            profile: record.profile.clone(),
            key: record.key,
            size: record.size,
            address: record.address.clone(),
            allowed_by: record.allowed_by.clone(),
            named: record.named,
            outcome,
            local_port: record.local_port,
            remote_port: record.remote_port,
            // No tool names a key of Mimir's: they are on the list of
            // exceptions.
            ssh_key: None,
        }
    }

    /// Writes an entry whose loss changes nothing about what happens: the
    /// call is refused anyway, or it has been carried out already.
    /// Nothing of the core waits for it but the call itself.
    async fn note(&self, record: &Record, outcome: AuditOutcome) {
        open_call::note(Arc::clone(&self.audit), self.entry(record, outcome)).await;
    }

    /// The whole way of a call, steps 1 to 8.
    async fn decide(
        &self,
        connection: u64,
        client: &ClientInfo,
        id: u64,
        tool: Tool,
        told: Option<AskedNotice>,
    ) -> Result<ServerMessage, Refusal> {
        let mut record = Record::of(connection, client, &tool);
        record.told = Mutex::new(told);
        // Before anything else, also before the log: a client in a loop
        // must cost next to nothing.
        self.count_call(&record).await?;

        // Steps 1 to 4.
        let checked = self
            .check_call(connection, &tool)
            .await
            .and_then(|()| past_sessions::held_back(&tool))
            .and_then(|()| valid(&tool));
        if let Err(refusal) = checked {
            self.note(&record, AuditOutcome::Refused(refusal.code))
                .await;
            return Err(refusal);
        }
        // A name is asked about and carried out as it will stand, and the
        // log says from here on whether the new pane gets one.
        let tool = with_clean_name(tool);
        record.named = names_at_creation(&tool);

        // Step 4b: an address is made and judged before anything is
        // recorded as allowed or asked.
        let opening = if opens_address(&tool) {
            match self.count_opening(&record.client) {
                Ok(()) => self.plan_opening(&tool).await,
                Err(refusal) => Err(refusal),
            }
        } else {
            Ok(None)
        };
        let opening = match opening {
            Ok(opening) => opening,
            Err(refusal) => {
                self.note(&record, AuditOutcome::Refused(refusal.code))
                    .await;
                return Err(refusal);
            }
        };
        if let Some(opening) = &opening {
            record.address = Some(LoggedAddress::of(&opening.url));
            // The remote was asked of a host, and that takes a while: what
            // the user switched off or isolated meanwhile is refused before
            // a question could be put about it.
            if opening.ask {
                if let Err(refusal) = self.check_call(connection, &tool).await {
                    self.note(&record, AuditOutcome::Refused(refusal.code))
                        .await;
                    return Err(refusal);
                }
            }
        }

        // Where the user lets AI clients work, one line with its Enter at the
        // prompt of a shell is a command from here on (`auto_mode::shell_line`).
        // The log keeps the name the client called it by.
        let command = self.as_a_command(&tool).await;
        let is_a_command_now = matches!(command, Ok(Some(_)));
        let tool = match command {
            Ok(command) => command.unwrap_or(tool),
            Err(refusal) => {
                self.note(&record, AuditOutcome::Refused(refusal.code))
                    .await;
                return Err(refusal);
            }
        };
        // A text with an Enter had to have the level of a command already
        // (`acts_as_keys`). Looked at once more as the command it is from
        // here on, so that this does not hang on how the text was classed: a
        // second net, before anything is put to the user or written as
        // allowed (finding L1 of the review of `d5067bfd..52146341`, which
        // took the level of the text for 3).
        if is_a_command_now {
            record.level = tool.level().number();
            if let Err(refusal) = self.check_call(connection, &tool).await {
                self.note(&record, AuditOutcome::Refused(refusal.code))
                    .await;
                return Err(refusal);
            }
        }

        // Step 4c: a command, a text or the line before Enter is judged
        // before anything is recorded as allowed or asked.
        let judged = match self.judge(&tool).await {
            Ok(judged) => judged,
            Err(refusal) => {
                self.note(&record, AuditOutcome::Refused(refusal.code))
                    .await;
                return Err(refusal);
            }
        };

        // Text or a key of level 3 goes in unasked only where the pane is
        // proven to wait for it. Or, for an Enter alone: where the core
        // would take it as the answer of this client to a question of
        // Mimir's hook in that terminal (`held`, the one exception to "only
        // the user answers that"); nothing is written or let through yet.
        let unasked = if self.enter_answers_the_hook(connection, &tool, false).await {
            Some(Unasked::Talking)
        } else {
            self.unasked(&tool).await
        };
        if types_into_pane(&tool) && unasked.is_none() {
            // A pane isolated or closed while that was asked is refused
            // like one that is not there, before a question could tell the
            // two apart.
            if let Err(refusal) = self.check_call(connection, &tool).await {
                self.note(&record, AuditOutcome::Refused(refusal.code))
                    .await;
                return Err(refusal);
            }
        }

        // A rule or a permission for the pane that lets the call through
        // without a question is named in its entries, and so is what let
        // text or a key through.
        let permission = self.permission_for(&record, &tool, judged.as_ref());
        // An answer to a held call is never put to the user: the question it
        // answers stands before the user already. What nothing lets through
        // is refused here (`held`).
        if held::answers_held(&tool) && permission.is_none() {
            let refusal = Self::held_needs_the_switch();
            self.note(&record, AuditOutcome::Refused(refusal.code))
                .await;
            return Err(refusal);
        }
        // What a permission lets through anyway does not hang on talking:
        // it is carried out as it was before there was such a switch.
        let unasked = unasked.filter(|way| *way != Unasked::Talking || permission.is_none());
        let talks = unasked == Some(Unasked::Talking);
        // Or the user said yes to this very call, which did not wait for it
        // (`auto_mode::asked`): used up here, whatever becomes of the call.
        record.answered = match permission {
            Some(_) => None,
            None => self.take_answer(&record, &tool, judged.as_ref()),
        };
        let answered = record.answered.is_some();
        // Which of the user's standing approvals it rests on: they may rest by
        // the time it is carried out. The developer mode is none.
        record.approved_by = permission
            .clone()
            .filter(|by| by != DEVELOPER_SSH)
            .or_else(|| {
                opening
                    .as_ref()
                    .and_then(|opening| opening.allowed_by.clone())
            });
        record.allowed_by = permission
            .clone()
            .or_else(|| answered.then(|| ANSWERED_BEFORE.to_owned()))
            .or_else(|| {
                unasked.map(|way| match way {
                    // With what named the agent there.
                    Unasked::Talking => self.talk_word(&tool),
                    way => way.word().to_owned(),
                })
            })
            .or_else(|| {
                opening
                    .as_ref()
                    .and_then(|opening| opening.allowed_by.clone())
            });

        // Whether the user is asked: a call of level 4 that nothing covers,
        // an address on a host that is not allowed, and text or a key of
        // level 3 where the pane is not proven to wait for it.
        let asks = (tool.level() == Level::Run && permission.is_none() && !answered && !talks)
            || opening.as_ref().is_some_and(|opening| opening.ask)
            || (types_into_pane(&tool) && unasked.is_none())
            || self.ends_a_forward_of_the_users(&record, &tool).await;
        let line = judged.as_ref().and_then(|judged| judged.line.as_deref());
        let question = asks.then(|| self.question_key(&tool, line));

        // Step 4d: the limits for a client that would open a pane or ask
        // what the user has just refused.
        if let Err(refusal) = self.within_limits(&record, &tool, question) {
            // A pane isolated meanwhile is refused like one that is not
            // there.
            let checked = self.check_call(connection, &tool).await;
            let refusal = checked.err().unwrap_or(refusal);
            self.note(&record, AuditOutcome::Refused(refusal.code))
                .await;
            return Err(refusal);
        }

        // Step 5. Nothing is asked of the user and nothing is carried out
        // without this entry.
        let Some(open) = self.let_through(&record).await else {
            let refusal = fixed(RefusalCode::Busy, CALL_NOT_RECORDED);
            self.note(&record, AuditOutcome::Refused(refusal.code))
                .await;
            return Err(refusal);
        };

        // Steps 6 and 7. If this future is dropped in between, `open` says
        // what became of the call all the same.
        let outcome = self
            .perform(&record, id, tool, opening, judged, question, unasked, &open)
            .await;

        // Step 8.
        open.ends(match &outcome {
            Ok(_) => AuditOutcome::Done,
            Err(refusal) => AuditOutcome::Refused(refusal.code),
        })
        .await;
        outcome
    }

    /// Step 5: writes that the call is let through. `None` if that cannot
    /// be written. What it gives back owes the log the second entry: the
    /// one way to the first entry is the one that cannot forget the second.
    async fn let_through(&self, record: &Record) -> Option<OpenCall> {
        let allowed = self.entry(record, AuditOutcome::Allowed);
        OpenCall::let_through(Arc::clone(&self.audit), Arc::clone(&self.clock), allowed).await
    }

    /// Hands a tool that passed every check to the executor. Dropped before
    /// the answer is there (the client left), it goes on by itself until
    /// the answer comes, and tells `open` what that was: what the window
    /// was told to do it does, whoever asked for it. `born`: what a pane it
    /// opens takes over (`auto_mode`).
    fn carry(
        &self,
        record: &Record,
        tool: Tool,
        unasked: Option<Unasked>,
        mut born: auto_mode::Born,
        open: &OpenCall,
    ) -> Carrying {
        let executor = Arc::clone(&self.executor);
        let state = Arc::clone(&self.state);
        let open = open.clone();
        let client = (record.connection != 0).then(|| record.client_key());
        let opener = client.clone().filter(|_| opens_pane(&tool));
        let counted = Arc::clone(&self.state);
        // Given in one look with what it rests on, and ended with it.
        let talks_to = tool.pane().filter(|_| unasked == Some(Unasked::Talking));
        let permit = talks_to.and_then(|pane| self.state().permit_to_talk(pane));
        // Ended as well where the client goes before the Enter went in.
        let ends_with_the_client = permit.clone();
        Carrying::new(
            Box::pin(async move {
                // From here on the window may have been told.
                open.stands(AuditOutcome::Unknown);
                let carried = match (tool, unasked, born.opens_in.take()) {
                    // Let through because the program takes pasted text: as
                    // pasted text or not at all, never as keys.
                    (Tool::WriteText { pane, text }, Some(Unasked::Paste), _) => {
                        executor.write_as_paste(pane, text).await
                    }
                    // Let through because an agent is proven to read the
                    // terminal: the core proves it again where it writes,
                    // and never sends a text and its Enter in one piece.
                    (Tool::WriteText { pane, text }, Some(Unasked::Talking), _) => {
                        match (auto_mode::text_and_enter(&text), permit) {
                            (Some((body, enter)), Some(permit)) => {
                                let body = body.map(str::to_owned);
                                executor.talk_to(pane, body, enter, permit).await
                            }
                            _ => Err(fixed(RefusalCode::Invalid, auto_mode::TALKING_GONE)),
                        }
                    }
                    (Tool::SendEnter { pane, .. }, Some(Unasked::Talking), _) => match permit {
                        Some(permit) => executor.talk_to(pane, None, true, permit).await,
                        None => Err(fixed(RefusalCode::Invalid, auto_mode::TALKING_GONE)),
                    },
                    // A key goes the way of every key, but not on a permit
                    // that is over.
                    (_, Some(Unasked::Talking), _) if permit.is_none() => {
                        Err(fixed(RefusalCode::Invalid, auto_mode::TALKING_GONE))
                    }
                    // Where the pane it comes from stands.
                    (tool, _, Some(directory)) => executor.open_in(tool, directory).await,
                    (tool, _, None) => executor.carry_out(tool).await,
                }
                .map_err(from_executor);
                open.stands(match &carried {
                    Ok(_) => AuditOutcome::Done,
                    Err(refusal) => AuditOutcome::Refused(refusal.code),
                });
                // Counted here and not by the call: a client that leaves
                // while its panes open would otherwise open any number.
                if let (Some(by), Ok(Carried::Opened { pane })) = (opener, &carried) {
                    count_pane(&state, by, *pane);
                    state
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .born(*pane, born);
                }
                carried
            }),
            client,
            counted,
            ends_with_the_client,
        )
    }

    /// Puts a question to the user and waits for the answer. The user's
    /// time ([`Gate::confirm_patience`]) runs from the moment the window
    /// says the question is shown; until then the gate waits at most
    /// [`QUEUE_PATIENCE`]. Whatever is not an answer of the user in that
    /// time is no.
    ///
    /// With the answer comes the way it reached the window, if the window
    /// said so (`answer_way`).
    async fn ask_user(&self, question: Confirmation, offer: Offer) -> (Verdict, Option<AnswerWay>) {
        let patience = self.confirm_patience();
        let (shown, seen) = Shown::new(patience);
        let how = shown.how();
        let mut asking = self.executor.ask_user(question, offer, shown);
        let before_shown = timeout(QUEUE_PATIENCE, async {
            tokio::select! {
                verdict = &mut asking => Some(verdict),
                // Shown, or the window let go of the signal without a
                // word: either way the user's time runs from now.
                _ = seen => None,
            }
        })
        .await;
        let verdict = match before_shown {
            Ok(Some(verdict)) => verdict,
            Ok(None) => timeout(patience, asking).await.unwrap_or(Verdict::Refuse),
            // Never shown in time.
            Err(_) => Verdict::Refuse,
        };
        (verdict, how.get())
    }

    /// Steps 0 to 3 for a call on this connection: what [`Gate::check`]
    /// looks at, and the client itself, whether it is still one and how far
    /// it may go (`clients`). Of all the levels the strictest holds.
    async fn check_call(&self, connection: u64, tool: &Tool) -> Result<(), Refusal> {
        self.admit(tool)?;
        self.within_client(connection, tool)?;
        self.check(tool).await
    }

    /// Steps 1 to 3: access, the level, the profile and the pane the tool
    /// names, with the highest level of that pane.
    async fn check(&self, tool: &Tool) -> Result<(), Refusal> {
        self.admit(tool)?;
        self.not_a_server(tool)?;
        // Another window may have isolated the session of a pane since. Here,
        // because every call passes here at its beginning and once more right
        // before it is carried out.
        self.look_elsewhere().await;
        // Every pane the call names: `move_pane` names two, and the second
        // is held to the same rule as the first.
        let named: Vec<u64> = tool.pane().into_iter().chain(tool.second_pane()).collect();
        if named.is_empty() {
            return self.within_pane_levels(tool, named);
        }
        // An isolated pane takes the same way as one that is not there, up
        // to the same answer: the executor is asked in both cases, and what
        // is isolated is looked up after it has answered.
        let panes = self.executor.panes().await.map_err(from_executor)?;
        let known =
            |pane: u64| panes.iter().any(|info| info.pane == pane) && !self.is_isolated(pane);
        if !named.iter().copied().all(known) {
            return Err(fixed(RefusalCode::UnknownPane, UNKNOWN_PANE));
        }
        // Only of panes the client may know of: a level never tells an
        // isolated pane from one that is not there.
        self.within_pane_levels(tool, named)
    }

    /// Whether every pane a call touches has a highest level that allows it
    /// (`docs/SPEC.md`, "Höchste Stufe je Pane"). The one place that checks
    /// it. `named` are the panes the call names, each of them there and not
    /// isolated.
    ///
    /// `end_host_session` names a session and no pane, and ends the program
    /// of the pane that shows it: that pane counts as well, unless it is
    /// kept from clients (the window answers for such a session as for one
    /// that is not there).
    fn within_pane_levels(&self, tool: &Tool, named: Vec<u64>) -> Result<(), Refusal> {
        let level = tool.level();
        // No pane has less than level 1.
        if level == Level::Read {
            return Ok(());
        }
        let levels = self.pane_levels();
        // Where the levels that are kept cannot be read, no pane has more
        // than level 1 (`place`).
        let capped = self.caps_every_pane();
        if levels.is_empty() && !capped {
            return Ok(());
        }
        let mut touched = named;
        if let Tool::EndHostSession { profile, session } = tool {
            let profile = Some(profile).filter(|profile| *profile != THIS_MACHINE);
            let showing: Vec<u64> = self
                .state()
                .places
                .iter()
                .filter(|(_, place)| place.profile.as_ref() == profile && place.session == *session)
                .map(|(pane, _)| *pane)
                .collect();
            touched.extend(showing.into_iter().filter(|pane| !self.is_isolated(*pane)));
        }
        if capped && !touched.is_empty() {
            return Err(fixed(RefusalCode::Level, PANE_LEVEL_LOW));
        }
        if touched
            .iter()
            .filter_map(|pane| levels.get(pane))
            .any(|highest| level > *highest)
        {
            return Err(fixed(RefusalCode::Level, PANE_LEVEL_LOW));
        }
        Ok(())
    }

    /// A tool on the host of a profile is refused if the user made that
    /// profile a server, as the stored entry says, not the window. An entry
    /// that cannot be read or does not pass the check is refused alike.
    /// Without a store the gate cannot tell; the window refuses then.
    fn not_a_server(&self, tool: &Tool) -> Result<(), Refusal> {
        let profile = match tool {
            Tool::ConnectProfile { profile, .. }
            | Tool::ListHostSessions { profile }
            | Tool::OpenHostSession { profile, .. }
            | Tool::EndHostSession { profile, .. }
            | Tool::AddForward { profile, .. }
            | Tool::RemoveForward { profile, .. }
            | Tool::ListAgentSessions { profile }
            | Tool::ResumeAgentSession { profile, .. } => profile,
            _ => return Ok(()),
        };
        match self.standing(&self.seals().reading(), profile) {
            ProfileStanding::Reachable => Ok(()),
            // A call that names a profile the store does not have reaches
            // nothing: the window answers that there is none, and the core
            // opens no connection for a profile it does not keep. What
            // still lives of such a profile (a pane, a forward) is kept
            // from clients all the same
            // ([`ProfileStanding::keeps_from_clients`]).
            ProfileStanding::Absent => Ok(()),
            ProfileStanding::Server | ProfileStanding::WithoutSeal => {
                Err(fixed(RefusalCode::Barred, SERVER_PROFILE))
            }
        }
    }

    /// How the stored profile of this id stands for clients under this
    /// reading of the seals (`docs/SPEC.md`, "Siegel über Einträge, die
    /// Rechte geben oder etwas verbergen"). The one place that reads a
    /// profile for the gate: every pane, forward and call goes through it,
    /// so that an entry that is missing, deleted or unreadable can never
    /// read as one that reaches its host. This machine is no profile, and
    /// no server; without a store the gate cannot tell, and the window
    /// decides.
    fn standing(&self, reading: &Reading, profile: &str) -> ProfileStanding {
        if profile == THIS_MACHINE {
            return ProfileStanding::Reachable;
        }
        let Some(store) = self.store() else {
            // A place that does not open (`place`) is an entry that does
            // not read, not a gate without profiles.
            if self.data_unusable() {
                return ProfileStanding::Server;
            }
            return ProfileStanding::Reachable;
        };
        // One read of its entry; the core opens a client's pane only from
        // a read of its own of the same kind (`Profiles::get_for_client`).
        match crate::profiles::for_clients(&store, reading, profile) {
            ForClients::Server | ForClients::Unreadable => ProfileStanding::Server,
            ForClients::Absent => ProfileStanding::Absent,
            ForClients::WithoutSeal => ProfileStanding::WithoutSeal,
            ForClients::Reachable(..) => ProfileStanding::Reachable,
        }
    }

    /// Whether this is the host of a stored profile that clients may reach
    /// ([`Gate::standing`]), and of none that they may not: only there does
    /// a plain `ssh` go unasked with the switch SSH of the developer mode
    /// (finding G5). The name is compared as it is written in both.
    ///
    /// Where the command names a user or a port (`ssh root@host`, `ssh -p
    /// 2222 host`), one of those profiles has to have that user and that
    /// port: a profile `dev@host:22` is no word for `root` on its host, nor
    /// for whatever listens on another port there (finding S10 of the
    /// second review of what landed, 24 December 2026). A command that
    /// names neither goes by `ssh`'s own configuration, as before.
    fn is_target_of_a_profile(&self, target: &command::RemoteTarget<'_>) -> bool {
        let Some(store) = self.store() else {
            return false;
        };
        let reading = self.seals().reading();
        let Ok(entries) = reading.entries(&store, seal::PROFILE_KIND) else {
            return false;
        };
        let of_host: Vec<_> = entries
            .iter()
            .filter(|read| {
                read.shown_only()
                    .get("host")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|named| named.eq_ignore_ascii_case(target.host))
            })
            .collect();
        let named = of_host.iter().any(|read| {
            let shown = read.shown_only();
            let user = shown.get("user").and_then(serde_json::Value::as_str);
            let port = shown
                .get("port")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(22);
            target.user.is_none_or(|wanted| user == Some(wanted))
                && target
                    .port
                    .is_none_or(|wanted| wanted.parse::<u64>().ok() == Some(port))
        });
        named
            && of_host
                .iter()
                .all(|read| self.standing(&reading, read.id()) == ProfileStanding::Reachable)
    }

    /// The profiles the window lists, each with what it is for as it
    /// reaches clients, from one read of its entry ([`Gate::standing`]):
    /// only a profile that is reachable says what its entry says; every
    /// other one is told as a server. Without a store the gate cannot tell,
    /// and the window's word stands.
    fn purposes_for_clients(&self, profiles: Vec<ProfileInfo>) -> Vec<ProfileInfo> {
        let Some(store) = self.store() else {
            // Nothing of a way is the window's to say: only the core's own
            // read of a reachable profile counts for it.
            return profiles
                .into_iter()
                .map(|info| ProfileInfo { hops: 0, ..info })
                .collect();
        };
        let reading = self.seals().reading();
        profiles
            .into_iter()
            .map(|info| {
                let stands = crate::profiles::for_clients(&store, &reading, &info.profile);
                // The length of the way as well: from the same read, never
                // as the window says it, and nothing of a profile no client
                // reaches. The names of the jump hosts stay here (review of
                // the patch for chains, S5).
                let (purpose, hops) = match stands {
                    ForClients::Reachable(profile, _) => (
                        profile.purpose,
                        u8::try_from(profile.jumps.len()).unwrap_or(u8::MAX),
                    ),
                    _ => (Some(mimir_proto::ssh::SshPurpose::Server), 0),
                };
                ProfileInfo {
                    purpose,
                    hops,
                    ..info
                }
            })
            .collect()
    }

    /// Steps 1 and 2, from one look at the settings.
    fn admit(&self, tool: &Tool) -> Result<(), Refusal> {
        let settings = self.settings();
        if !settings.enabled {
            return Err(fixed(RefusalCode::Disabled, DISABLED));
        }
        let level = tool.level();
        if !settings.levels.allows(level) {
            return Err(fixed(RefusalCode::Level, level_off(tool, level)));
        }
        Ok(())
    }

    /// Steps 6 and 7: the user's yes where it is needed, then the tool.
    /// `question` is the key of the question ([`Gate::question_key`]) if the
    /// user has to be asked; `unasked` says why text or a key of level 3
    /// needs no question.
    #[allow(clippy::too_many_arguments)]
    async fn perform(
        &self,
        record: &Record,
        id: u64,
        tool: Tool,
        opening: Option<Opening>,
        judged: Option<Judged>,
        question: Option<u64>,
        unasked: Option<Unasked>,
        open: &OpenCall,
    ) -> Result<ServerMessage, Refusal> {
        let client = &record.client;
        // The line the question is about, as it was judged.
        let line_asked = judged.as_ref().and_then(|judged| judged.line.clone());
        // What the user said yes to and for how long.
        let mut answered = None;
        if let Some(question_key) = question {
            // In a pane in auto mode no command holds its client up: it is
            // put to the user, and the call ends here.
            let aside = judged
                .as_ref()
                .and_then(|judged| self.ask_aside(record, &tool, judged, question_key));
            if let Some(told) = aside {
                return Err(told);
            }
            let isolations = self.isolations(&tool);
            // A simple command with no danger may be allowed by its
            // beginning; everything else of Enter once or no.
            let offer = match &judged {
                Some(judged) if !judged.check.words.is_empty() => Offer::Command,
                _ => offer_for(&tool),
            };
            let words = judged
                .as_ref()
                .map(|judged| judged.check.words.clone())
                .unwrap_or_default();
            let sets = judged
                .as_ref()
                .map(|judged| judged.check.sets.clone())
                .unwrap_or_default();
            // An address is asked about as the link it is, whichever tool
            // made it: the user sees it whole and may allow its host.
            let asked_about = match &opening {
                Some(opening) => Tool::OpenLink {
                    url: opening.url.clone(),
                },
                None => tool.clone(),
            };
            // A host that came from the Git remote of a pane is not
            // allowed for good from this question: the program in the
            // pane chose it. Once or no (finding GF-L5).
            let offer = match (&opening, &tool) {
                (Some(_), Tool::OpenReference { .. }) => Offer::Once,
                (Some(_), _) => offer_for(&asked_about),
                (None, _) => offer,
            };
            // While the approvals rest none is made: once or no, and nothing
            // to put a command into.
            let rests = !self.standing_counts();
            let offer = if rests { Offer::Once } else { offer };
            let once = self.only_once(&asked_about, judged.as_ref(), offer, rests);
            let check = judged.map(|judged| judged.check).map(|check| {
                if rests {
                    Check {
                        words: Vec::new(),
                        sets: Vec::new(),
                        ..check
                    }
                } else {
                    check
                }
            });
            let question = Confirmation {
                client: client.clone(),
                tool: asked_about,
                // Only where the gate found something to show.
                check: check.filter(|check| {
                    !check.dangers.is_empty() || check.shown.is_some() || !check.words.is_empty()
                }),
                once,
            };
            // Dropped while the question stands (the client went or took
            // the call back): the log says it was not confirmed.
            open.stands(AuditOutcome::Refused(RefusalCode::NotConfirmed));
            let asked_at = self.clicked();
            record.tell_asked();
            let (verdict, way) = self.ask_user(question, offer).await;
            // The moment of the answer: what the user takes away from here on
            // is the later word, whatever is waited for in between.
            let clicked = self.clicked();
            // Answered, and nothing is carried out yet.
            open.stands(AuditOutcome::ClientLeft);
            if verdict == Verdict::Refuse {
                // A no and no answer alike: neither is asked again at once.
                self.remember_refused(question_key);
                if let Some(pane) = tool.pane() {
                    self.state().void_answers_in(pane);
                }
            }
            // While the approvals rest, also since the question was put, a yes
            // that would last is a yes to this call and to nothing more.
            let mut only_once = None;
            let verdict = if verdict != Verdict::Refuse && (rests || !self.standing_counts()) {
                // The question offered no more while they rested before it.
                only_once = verdict.lasts().then(|| self.approvals_rest_since(asked_at));
                Verdict::Once
            } else {
                verdict
            };
            // An answer the question did not offer is no.
            let fits = match verdict {
                Verdict::CommandForPane(count) | Verdict::CommandAlways(count) => {
                    count <= words.len()
                }
                Verdict::CommandIntoSet { words: count, set } => {
                    count <= words.len() && set < sets.len()
                }
                _ => true,
            };
            let verdict = if offer.offers(verdict) && fits {
                verdict
            } else {
                Verdict::Refuse
            };
            if verdict == Verdict::Refuse {
                let said = match tool {
                    Tool::SendEnter { .. } => ENTER_NOT_CONFIRMED,
                    _ => NOT_CONFIRMED,
                };
                return Err(fixed(RefusalCode::NotConfirmed, said));
            }
            // The log says by which way the yes came, so that a yes
            // nobody gave can be found (`answer_way`).
            open.allowed_by_the_user(way);
            answered = Some((verdict, only_once, words, sets, isolations, clicked));
        }
        // Where clients may talk to an agent one call types after the other,
        // and everything below is looked at in its turn.
        let turn = self
            .turn_to_type(&tool, unasked == Some(Unasked::Talking))
            .await;
        // Right before the call is carried out, on every path: access, the
        // level and the pane are looked at once more. The user may have
        // switched them off, isolated the pane or closed it while a
        // question stood or the remotes were looked up. So is the client.
        self.check_call(record.connection, &tool).await?;
        past_sessions::held_back(&tool)?;
        // Nobody was asked because of an approval, and the user has them rest
        // since: not carried out. The next call asks.
        if let (None, Some(by)) = (question, &record.approved_by) {
            if by == PANE_AUTO {
                // And auto mode of the pane may be off since: the later word.
                self.auto_still_lets(record.connection, &tool).await?;
            } else if !self.still_approved(by) {
                return Err(fixed(RefusalCode::Invalid, APPROVALS_REST));
            }
        }
        // The same for a yes from before this call.
        if let Some(yes) = &record.answered {
            self.answer_still_holds(record.connection, &tool, yes)
                .await?;
        }
        // Nor anything unasked where nobody can say any more whether another
        // window has isolated the session (`elsewhere`).
        let is_let_through = record.allowed_by.is_some() && record.answered.is_none();
        let is_in_doubt = tool
            .pane()
            .is_some_and(|pane| self.state().is_in_doubt(pane));
        if question.is_none() && is_let_through && is_in_doubt {
            return Err(fixed(RefusalCode::Invalid, APPROVALS_REST));
        }
        if let Some((verdict, only_once, words, sets, isolations, clicked)) = answered {
            // Only now is a permission kept: one for a pane that was
            // isolated while the question stood would outlast the isolation.
            let opening = opening.as_ref();
            let kept = self.keep(
                record, &tool, opening, verdict, &words, &sets, isolations, clicked,
            );
            if let Some(why) = only_once.or(kept.err()) {
                self.executor.no_more_than_once(why.clone()).await;
                self.note_void(&why);
            }
            // And what the user said yes to: the line, or the waiting
            // shell.
            self.still_as_asked(&tool, line_asked.as_deref()).await?;
        }
        let tool = if let Some(opening) = opening {
            Tool::OpenLink { url: opening.url }
        } else {
            tool
        };

        let expected = match &tool {
            Tool::ListPanes {} => return self.list(id).await,
            Tool::WaitFor {
                pane,
                until,
                timeout_ms,
            } => {
                let until = until.unwrap_or(WaitUntil::Change);
                return self
                    .wait(record, id, &tool, *pane, until, *timeout_ms)
                    .await;
            }
            Tool::CurrentAccess {} => return Ok(self.current_access(record.connection, id)),
            Tool::ListPaneRights {} => return self.pane_rights(id).await,
            Tool::EndAutoMode { pane } => {
                self.end_auto_for_client(*pane).await;
                return Ok(ServerMessage::Done { id, changed: None });
            }
            Tool::HeldCall {
                pane,
                question,
                allow,
            } => {
                return self
                    .held_call(record, id, *pane, *question, *allow)
                    .await;
            }
            Tool::ReadPane { pane, .. } => Expected::Content(*pane),
            Tool::OpenPane { .. } | Tool::ConnectProfile { .. } | Tool::OpenHostSession { .. } => {
                Expected::Opened
            }
            Tool::ListProfiles {} => Expected::Profiles,
            Tool::ListHostSessions { profile } => Expected::HostSessions(profile.clone()),
            Tool::ReadAgent { pane } => Expected::Agent(*pane),
            Tool::ReadRecord { pane, .. } => Expected::Record(*pane),
            Tool::ReadInbox {} => Expected::Inbox,
            Tool::ListFolders {} => Expected::Folders,
            Tool::CreateFolder { .. } => Expected::FolderCreated,
            Tool::ListForwards {} => Expected::Forwards,
            // Held back: these two have no answer, and nothing leads from
            // a call of either to the window (`past_sessions`).
            Tool::ListAgentSessions { .. } | Tool::ResumeAgentSession { .. } => {
                return Err(fixed(RefusalCode::Barred, past_sessions::HELD_BACK));
            }
            Tool::EndHostSession { .. } | Tool::AddForward { .. } | Tool::RemoveForward { .. } => {
                Expected::Done
            }
            Tool::FocusPane { .. }
            | Tool::OpenReference { .. }
            | Tool::OpenLink { .. }
            | Tool::MinimizePane { .. }
            | Tool::RestorePane { .. }
            | Tool::ZoomPane { .. }
            | Tool::WriteText { .. }
            | Tool::SendEnter { .. }
            | Tool::RunCommand { .. }
            | Tool::SendKey { .. }
            | Tool::ShowInbox {}
            | Tool::ShowAgentPanel { .. }
            | Tool::HideAgentPanel {}
            | Tool::SetTextSize { .. }
            | Tool::ClosePane { .. }
            | Tool::DetachPane { .. }
            | Tool::NamePane { .. }
            | Tool::MoveToFolder { .. }
            | Tool::RemoveFolder { .. }
            | Tool::RenameFolder { .. }
            | Tool::MoveFolder { .. }
            | Tool::ShowTerminalOverview {}
            | Tool::ShowAgentOverview {}
            | Tool::ShowSidebar {}
            | Tool::HideSidebar {}
            | Tool::ShowPage { .. }
            | Tool::FoldGroup { .. }
            | Tool::ResizeSplit { .. }
            | Tool::SetWidth { .. }
            | Tool::MovePane { .. } => Expected::Done,
        };
        // Text or a key of level 3 that nobody was asked about goes in on a
        // proof, and since the proof was made the log was written (which
        // may wait for another Mimir) and the pane looked up: a program
        // that started in the pane meanwhile, an agent's dialog for one,
        // would get the key or the paste. The proof is made once more, as
        // `still_as_asked` does after a question, right before the window
        // is told (finding L1 of the audit of 24 December 2026).
        if let Some(way) = unasked {
            // An Enter that answers a question of Mimir's hook: here the
            // core writes its entries and lets one Enter through (`held`).
            // Whether it did shows in the proof that follows, which names
            // no agent while that question is the user's alone.
            if way == Unasked::Talking {
                self.enter_answers_the_hook(record.connection, &tool, true)
                    .await;
            }
            if self.unasked(&tool).await != Some(way) {
                return Err(fixed(RefusalCode::Invalid, way.gone()));
            }
            // The host was asked for that, which may take seconds: access,
            // the level and the client are looked at behind it (finding M6
            // of the review of `w-auto5`).
            self.check_call(record.connection, &tool).await?;
            // Last, with nothing waited for behind it.
            let is_in_doubt = tool
                .pane()
                .is_some_and(|pane| self.state().is_in_doubt(pane));
            let still = way != Unasked::Talking || self.may_talk(&tool);
            if is_in_doubt || !still {
                return Err(fixed(RefusalCode::Invalid, way.gone()));
            }
        }
        // What the window says it changed is held against the call as the
        // window got it.
        let asked = matches!(expected, Expected::Done).then(|| tool.clone());
        // From which pane a new one comes is asked before there is one.
        let born = if opens_pane(&tool) {
            self.born_from(record, &tool).await
        } else {
            auto_mode::Born::default()
        };
        self.goes_into_a_pane(&tool);
        let carried = self.carry(record, tool, unasked, born, open).await;
        self.has_typed(turn);
        let carried = carried?;
        // What was read of a pane is held back below if the pane is isolated
        // by now, also in another window.
        if !matches!(expected, Expected::Done | Expected::Opened) {
            self.look_elsewhere().await;
        }
        // Who opened a forward decides who may end it unasked.
        if let Some(asked) = &asked {
            self.note_forward(record, asked);
        }
        match (expected, carried) {
            (Expected::Done, Carried::Done) => Ok(ServerMessage::Done { id, changed: None }),
            (Expected::Done, Carried::Changed(change))
                if asked.as_ref().is_some_and(|asked| change.belongs_to(asked)) =>
            {
                Ok(ServerMessage::Done {
                    id,
                    changed: Some(change),
                })
            }
            // The call was carried out; a change that does not belong to
            // it is not passed on, and neither is it taken for a refusal.
            (Expected::Done, Carried::Changed(_)) => Ok(ServerMessage::Done { id, changed: None }),
            (
                Expected::Content(asked),
                Carried::Content {
                    pane,
                    text,
                    complete,
                    marker,
                    blanked,
                },
            ) if pane == asked => {
                // The user may have isolated the pane while it was read:
                // then what was read stays here.
                if self.is_isolated(pane) {
                    return Err(fixed(RefusalCode::UnknownPane, UNKNOWN_PANE));
                }
                // No private key goes to a client, also not one the user
                // showed in the pane themselves. The core has hidden them
                // on the whole pane before it cut a piece out (`reading`);
                // this is the second layer.
                let (text, _) = command::hide_private_keys(&text);
                Ok(ServerMessage::Content {
                    id,
                    pane,
                    text,
                    complete,
                    marker,
                    blanked,
                })
            }
            // A pane the executor has just opened is not isolated. If it is
            // marked so all the same, its number is not for the client.
            (Expected::Opened, Carried::Opened { pane }) if !self.is_isolated(pane) => {
                let auto_mode = self.is_born_auto(pane).await;
                let boxed = self.boxed_for_clients().await.contains(&pane);
                Ok(ServerMessage::Opened {
                    id,
                    pane,
                    auto_mode,
                    boxed,
                })
            }
            // What each profile is for as it stands for clients (finding L6
            // of the third review): one that does not reach clients as its
            // entry stands now is told as a server, whatever the window
            // or the file says.
            (Expected::Profiles, Carried::Profiles(profiles)) => {
                let profiles = self.purposes_for_clients(profiles);
                Ok(ServerMessage::Profiles { id, profiles })
            }
            // Only names that can be sessions of the profile that was
            // asked about are passed on: nothing else the window may have
            // put there reaches a client as the name of a session.
            (
                Expected::HostSessions(profile),
                Carried::HostSessions {
                    connected,
                    sessions,
                },
            ) if sessions.iter().all(|session| session_of(&profile, session)) => {
                Ok(ServerMessage::HostSessions {
                    id,
                    connected,
                    sessions,
                })
            }
            // Only of the pane that was asked about, and only in the
            // form a client may get.
            (Expected::Agent(asked), Carried::Agent { pane, known, agent })
                if pane == asked && agent_fits(known, agent.as_ref()) =>
            {
                // The user may have isolated the pane while its agent was
                // asked about: then what was learned stays here.
                if self.is_isolated(pane) {
                    return Err(fixed(RefusalCode::UnknownPane, UNKNOWN_PANE));
                }
                Ok(ServerMessage::Agent {
                    id,
                    pane,
                    known,
                    agent,
                })
            }
            (Expected::Inbox, Carried::Inbox(waiting)) => {
                // Looked up after the window has answered, as for the list
                // of panes: a pane the user isolated meanwhile is left out
                // as well.
                let isolated = self.isolated();
                let waiting = waiting
                    .into_iter()
                    .filter(|info| !isolated.contains(&info.pane))
                    .collect();
                Ok(ServerMessage::Inbox { id, waiting })
            }
            // Only folders in the form the window keeps them: an id of the
            // store's form and a name as the field for names leaves it.
            // Their panes without the isolated ones, looked up after the
            // window has answered.
            (Expected::Folders, Carried::Folders(folders)) if folders.iter().all(folder_fits) => {
                let isolated = self.isolated();
                let folders = folders
                    .into_iter()
                    .map(|mut info| {
                        info.panes.retain(|pane| !isolated.contains(pane));
                        info
                    })
                    .collect();
                Ok(ServerMessage::Folders { id, folders })
            }
            (Expected::FolderCreated, Carried::FolderCreated { folder })
                if is_profile_id(&folder) =>
            {
                Ok(ServerMessage::FolderCreated { id, folder })
            }
            // Only of the pane that was asked about, and not more than a
            // client may get.
            (
                Expected::Record(asked),
                Carried::Record {
                    pane,
                    entries,
                    complete,
                },
            ) if pane == asked && entries.len() <= MAX_RECORD_ENTRIES as usize => {
                // The user may have isolated the pane while it was read:
                // then what was read stays here.
                if self.is_isolated(pane) {
                    return Err(fixed(RefusalCode::UnknownPane, UNKNOWN_PANE));
                }
                // No private key goes to a client: the core has blacked
                // them out before it kept an entry; this is the second
                // layer.
                let entries = entries
                    .into_iter()
                    .map(|mut entry| {
                        for text in [&mut entry.subject, &mut entry.text].into_iter().flatten() {
                            *text = command::hide_private_keys(text).0;
                        }
                        entry
                    })
                    .collect();
                Ok(ServerMessage::Record {
                    id,
                    pane,
                    entries,
                    complete,
                })
            }
            // Only forwards in the form one may have: anything else the
            // window may have put there does not reach a client.
            (Expected::Forwards, Carried::Forwards(forwards))
                if forwards.iter().all(forward_fits) =>
            {
                // A forward the user made to a server is the user's: a
                // client is not told of it, as of nothing else of a server.
                // One whose profile is gone or cannot be read is left out
                // alike.
                let reading = self.seals().reading();
                let hides = |profile: &str| self.standing(&reading, profile).keeps_from_clients();
                let forwards = forwards
                    .into_iter()
                    .filter(|forward| !hides(&forward.profile))
                    .collect();
                Ok(ServerMessage::Forwards { id, forwards })
            }
            // Anything else is not passed on, least of all the content of
            // another pane than the one that was asked for.
            _ => Err(fixed(RefusalCode::Busy, WRONG_ANSWER)),
        }
    }

    /// Counts a call of a client on a connection, or refuses it if the
    /// client or all clients together made too many lately, or left too many
    /// behind that are still carried out ([`MAX_LEFT_PER_CLIENT`]). Such a refusal
    /// is in the log at most once in [`LIMITED_NOTED_MS`].
    async fn count_call(&self, record: &Record) -> Result<(), Refusal> {
        if record.connection == 0 {
            return Ok(());
        }
        let (refused, noted) = {
            let now = (self.clock)();
            let mut state = self.state();
            state
                .calls
                .retain(|_, pace| !pace.is_rested(now, CALLS_OF_A_CLIENT));
            let key = record.client_key();
            let mut mine = state.calls.get(&key).copied().unwrap_or_default();
            if !state.left_work.has_room(&key) {
                (TOO_MANY_LEFT, is_due(&mut state.calls_noted, now))
            } else if mine.has_room(now, CALLS_OF_A_CLIENT)
                && state.calls_all.has_room(now, CALLS_OF_ALL_CLIENTS)
            {
                mine.count(now, CALLS_OF_A_CLIENT);
                state.calls.insert(key, mine);
                state.calls_all.count(now, CALLS_OF_ALL_CLIENTS);
                return Ok(());
            } else {
                (TOO_MANY_CALLS, is_due(&mut state.calls_noted, now))
            }
        };
        if noted {
            self.note(record, AuditOutcome::Refused(RefusalCode::RateLimited))
                .await;
        }
        Err(fixed(RefusalCode::RateLimited, refused))
    }

    /// Whether a client on a connection may make this call by the limits
    /// for opening panes and for asking again what was just refused.
    /// `question` is the key of what the user would be asked.
    ///
    /// The panes are counted when they stand. A client has one call at a
    /// time, so two clients at the limit can pass it by one pane each.
    fn within_limits(
        &self,
        record: &Record,
        tool: &Tool,
        question: Option<u64>,
    ) -> Result<(), Refusal> {
        if record.connection == 0 {
            return Ok(());
        }
        let now = (self.clock)();
        let mut state = self.state();
        // A time after now is from a clock that was set back since.
        state
            .refused
            .retain(|(time, _)| *time <= now && now - *time < REFUSED_REST_MS);
        if question.is_some_and(|key| state.refused.iter().any(|(_, refused)| *refused == key)) {
            return Err(fixed(RefusalCode::RateLimited, JUST_REFUSED));
        }
        if opens_pane(tool) {
            let key = record.client_key();
            let mine = state.client_panes.values().filter(|by| **by == key).count();
            if mine >= MAX_PANES_PER_CLIENT
                || state.client_panes.len() >= MAX_PANES_ALL_CLIENTS
                || !state.panes_opened.has_room(now, PANES_OPENED)
            {
                return Err(fixed(RefusalCode::RateLimited, TOO_MANY_PANES));
            }
            state.panes_opened.count(now, PANES_OPENED);
        }
        Ok(())
    }

    /// What a question is about, as a number: the call as it would be
    /// carried out and the line at the cursor the question shows. The same
    /// from every client, so that another name does not ask anew.
    fn question_key(&self, tool: &Tool, line: Option<&str>) -> u64 {
        let call = serde_json::to_string(tool).unwrap_or_default();
        self.hasher.hash_one((tool.name(), call, line))
    }

    /// Remembers that the user did not say yes to this question.
    fn remember_refused(&self, question: u64) {
        let now = (self.clock)();
        let mut state = self.state();
        state.refused.push_back((now, question));
        while state.refused.len() > REFUSED_KEPT {
            state.refused.pop_front();
        }
    }

    /// How often the pane of this call was isolated until now.
    fn isolations(&self, tool: &Tool) -> u64 {
        tool.pane()
            .and_then(|pane| self.state().isolations.get(&pane).copied())
            .unwrap_or(0)
    }

    /// Keeps what the user allowed beyond this one call, after everything
    /// was checked once more. Nothing is kept if the pane was isolated since
    /// the question was put (`isolations` is what [`Gate::isolations`] said
    /// then), also if it is not isolated any more, nor if the user took
    /// anything away since the answer (`clicked`).
    #[allow(clippy::too_many_arguments)]
    fn keep(
        &self,
        record: &Record,
        tool: &Tool,
        opening: Option<&Opening>,
        verdict: Verdict,
        words: &[String],
        sets: &[SetOffered],
        isolations: u64,
        clicked: Clicked,
    ) -> Result<(), Void> {
        if !verdict.lasts() {
            return Ok(());
        }
        self.a_yes_begins();
        if self.isolations(tool) != isolations {
            return Err(VoidReason::PaneNotOpen.into());
        }
        // If a rule cannot be kept the call is still carried out, as the
        // user said yes, and the window says why no more came of it.
        let written = |done: bool| {
            if done {
                Ok(())
            } else {
                Err(self.take_void_or(clicked))
            }
        };
        let allows = match verdict {
            Verdict::Once | Verdict::Refuse => return Ok(()),
            Verdict::CommandAlways(count) => {
                let beginning = Allows::Command(words[..count].to_vec());
                return written(self.add_rule_at(clicked, &beginning));
            }
            Verdict::Always => {
                let allows = match opening {
                    Some(opening) => Allows::Host(opening.host.clone()),
                    None => Allows::Tool(tool.name().to_owned()),
                };
                return written(self.add_rule_at(clicked, &allows));
            }
            // Only into a set the question named.
            Verdict::CommandIntoSet { words: count, set } => {
                let set = sets.get(set);
                return written(
                    set.is_some_and(|set| self.add_set_rule_at(clicked, &set.id, &words[..count])),
                );
            }
            Verdict::CommandForPane(count) => InPane::Command(words[..count].to_vec()),
            Verdict::ForPane => InPane::of(tool),
        };
        let Some(pane) = tool.pane() else {
            return Err(VoidReason::Unknown.into());
        };
        let look = self.look_at_machine();
        if !look.standing_counts() {
            return Err(self.approvals_rest_since(clicked));
        }
        let older_count = self.pane_permissions_count(&look);
        // It lives in this window alone, and a "no" of another one that came
        // since the answer voids it all the same.
        self.hear_of_others();
        let mut state = self.state();
        // Looked at again under the lock that isolating takes as well.
        let now = state.isolations.get(&pane).copied().unwrap_or(0);
        let hidden = state.isolated.contains(&pane) || state.lacks(pane);
        // Taking the permissions of the pane away needs this lock as well.
        if now != isolations || hidden {
            return Err(VoidReason::PaneNotOpen.into());
        }
        if let Some(later_no) = Void::between(clicked.seen, state.seen()) {
            return Err(later_no);
        }
        {
            // What another window ended does not come back with a new one.
            if !older_count {
                state.pane_allowed.clear();
            }
            if state.pane_allowed.is_empty() {
                state.noted[MachineItem::Standing.at()] = Some(look.count(MachineItem::Standing));
            }
            state.pane_allowed.insert(Permitted {
                pane,
                to: record.caller(),
                allows,
            });
        }
        Ok(())
    }

    /// Why nothing that lasts can be allowed: the vault has to be opened, or the
    /// user has the approvals rest since `clicked`.
    fn approvals_rest_since(&self, clicked: Clicked) -> Void {
        if self.yes_waits_for_vault() {
            return self.take_void_or(clicked);
        }
        let taken = Void::between(clicked.seen, self.clicked().seen);
        taken.unwrap_or(VoidReason::Changed.into())
    }

    /// What lets a call of level 4 through without a question: `"pane"` if
    /// the user allowed this client this tool (or this key, or commands that
    /// begin so) for the pane, or the id of a rule for the tool. Never for a
    /// tool that reaches another machine. The pane is not isolated: step 3
    /// saw to that.
    fn permission_for(
        &self,
        record: &Record,
        tool: &Tool,
        judged: Option<&Judged>,
    ) -> Option<String> {
        // Where nobody can say whether another window has isolated the session
        // of the pane, no approval of any kind counts in it.
        let is_in_doubt = |pane| self.state().is_in_doubt(pane);
        if tool.pane().is_some_and(is_in_doubt) {
            return None;
        }
        // An answer to a held call: the user's one switch lets it through,
        // and nothing else does (`held`).
        if held::answers_held(tool) {
            return self.held_permission(tool);
        }
        let developer = self.developer();
        // The developer mode with its switch SSH: a pane on another
        // machine, and a simple command that only reaches one. Not
        // `end_host_session`, not `rm`, not Enter.
        if developer.ssh_free() {
            let free = match (tool, judged) {
                (Tool::ConnectProfile { .. }, _) => true,
                // A session on this machine is no SSH: the switch does not
                // reach it.
                (Tool::OpenHostSession { profile, .. }, _) => profile != THIS_MACHINE,
                (Tool::RunCommand { .. }, Some(judged)) => judged.only_remote,
                _ => false,
            };
            if free {
                return Some(DEVELOPER_SSH.to_owned());
            }
        }
        // Everything below is a standing approval: none counts while the user
        // has them rest, or where nobody can tell (`machine`).
        let look = self.look_at_machine();
        if !look.standing_counts() {
            return None;
        }
        let for_panes = self.pane_permissions_count(&look);
        if let (Tool::RunCommand { pane, .. }, Some(judged)) = (tool, judged) {
            // Only a simple command with no danger; by its whole first
            // words.
            if !judged.may_rule {
                // Nothing a rule could cover: only auto mode of the pane
                // lets it through, and only below the judge's hard list.
                return self.auto_lets(*pane, judged.auto_free);
            }
            let caller = record.caller();
            let in_pane = for_panes
                && self.state().pane_allowed.iter().any(|allowed| {
                    allowed.pane == *pane
                        && allowed.to == caller
                        && matches!(&allowed.allows, InPane::Command(beginning)
                        if command::covers(beginning, &judged.words))
                });
            if in_pane {
                return Some(PANE_PERMISSION.to_owned());
            }
            let ruled = self
                .rules()
                .into_iter()
                .find(|rule| {
                    matches!(&rule.allows, Allows::Command(beginning)
                        if command::covers(beginning, &judged.words))
                })
                .map(|rule| rule.id);
            if ruled.is_some() {
                return ruled;
            }
            // A set of approvals that is on in this pane.
            let by_set = self.set_that_covers(*pane, &judged.words);
            if by_set.is_some() {
                return by_set;
            }
            // The user lets simple commands run unasked in this pane.
            return self
                .simple_commands_unasked(*pane)
                .then(|| PANE_SIMPLE.to_owned())
                .or_else(|| self.auto_lets(*pane, judged.auto_free));
        }
        if tool.level() != Level::Run || asks_every_time(tool) {
            return None;
        }
        if let Some(pane) = tool.pane() {
            let permission = Permitted {
                pane,
                to: record.caller(),
                allows: InPane::of(tool),
            };
            if for_panes && self.state().pane_allowed.contains(&permission) {
                return Some(PANE_PERMISSION.to_owned());
            }
        }
        self.rules()
            .into_iter()
            .find(|rule| matches!(&rule.allows, Allows::Tool(name) if name == tool.name()))
            .map(|rule| rule.id)
    }

    /// Step 4c: judges what a call would have run. A command or a text
    /// that names SSH files is refused here, before anybody is asked, and
    /// so is a command for a pane whose shell does not wait at its prompt.
    /// `None` for a tool that runs nothing that could be judged.
    async fn judge(&self, tool: &Tool) -> Result<Option<Judged>, Refusal> {
        let reading = self.pattern_reading();
        // Where it cannot be said which of the user's patterns hold, any
        // command may be one: every command asks.
        let doubtful = reading.doubtful;
        let own: Vec<Vec<String>> = reading.patterns.into_iter().map(|own| own.words).collect();
        match tool {
            Tool::RunCommand { pane, command } => {
                // Where the shell stands, as the system says it: a relative
                // word is read from there, in every pane (it only makes the
                // judgment stricter), and auto mode builds on it.
                let stands = self.where_stands(*pane).await;
                let homes: Vec<&str> = stands.homes.iter().map(String::as_str).collect();
                let ground = stands.ground(&homes);
                let judgment = command::judge_at(command, &own, &ground.place);
                if judgment.refused {
                    return Err(fixed(RefusalCode::Barred, SSH_FILES));
                }
                let patience = self.state().remotes_patience;
                let waits = timeout(patience, self.executor.shell_waits(*pane))
                    .await
                    .ok()
                    .flatten();
                if waits != Some(true) {
                    // A pane isolated or closed meanwhile is refused like
                    // one that is not there.
                    self.check(tool).await?;
                    return Err(fixed(RefusalCode::Invalid, NOT_AT_PROMPT));
                }
                // What does not show in a command can make it read as another
                // than it is: the user looks at every such command, where
                // the question names the character.
                let doubtful = doubtful
                    || command
                        .chars()
                        .any(|character| is_hidden(character) && !breaks_line(character));
                let may_rule = judgment.may_be_ruled() && !doubtful;
                let words = if may_rule {
                    judgment.words[..command::suggested_words(&judgment.words)].to_vec()
                } else {
                    Vec::new()
                };
                let sets = if words.is_empty() {
                    Vec::new()
                } else {
                    self.sets_to_offer(*pane)
                };
                // What auto mode of the pane would leave asked. It counts only
                // where auto mode is on; elsewhere the question says it.
                let of_the_list = command::auto_limits(command, &own, &ground);
                let auto_would = !doubtful && of_the_list.is_empty();
                let limits = if self.state().has_auto(*pane) {
                    of_the_list
                } else {
                    vec![command::HardLimit::Unread]
                };
                // Nothing of the list is in it, and something else keeps it
                // asked: a hidden character, patterns or a record of the
                // user's that cannot be read.
                let why = limits
                    .first()
                    .map_or("Mimir cannot tell enough to let it run", |limit| {
                        limit.reason()
                    });
                Ok(Some(Judged {
                    check: Check {
                        dangers: judgment.dangers.clone(),
                        shown: None,
                        words,
                        sets,
                    },
                    may_rule,
                    only_remote: !doubtful
                        && judgment
                            .remote_target()
                            .is_some_and(|target| self.is_target_of_a_profile(&target)),
                    auto_free: !doubtful && limits.is_empty(),
                    auto_would,
                    why,
                    directory: stands.directory.clone(),
                    words: judgment.words,
                    line: None,
                }))
            }
            Tool::WriteText { text, .. } => {
                // Text may be prose for a program that waits in the pane:
                // its first word is no program (`command::judge_text`).
                let judgment = command::judge_text(text, &own);
                if judgment.refused || command::names_ssh_file(text) {
                    return Err(fixed(RefusalCode::Barred, SSH_FILES));
                }
                // Plain text runs nothing yet; with keys in it, it does.
                if tool.level() != Level::Run {
                    return Ok(None);
                }
                // Its keys act on what stands at the cursor already: that
                // line is judged and shown with it, as before Enter.
                let Some(pane) = tool.pane() else {
                    return Ok(Some(Judged::warning(judgment.dangers, None)));
                };
                let line = self.line_at_cursor(pane).await;
                let mut dangers = judgment.dangers;
                if let Some(line) = &line {
                    let standing = standing_line::judge(line, &own);
                    if standing.refused {
                        return Err(fixed(RefusalCode::Barred, SSH_FILES));
                    }
                    dangers.extend(standing.dangers);
                    dangers.sort();
                    dangers.dedup();
                }
                Ok(Some(Judged::warning(dangers, line)))
            }
            Tool::SendEnter { pane } => {
                let line = self.line_at_cursor(*pane).await;
                let Some(standing) = &line else {
                    return Ok(Some(Judged::warning(Vec::new(), None)));
                };
                let judgment = standing_line::judge(standing, &own);
                if judgment.refused {
                    return Err(fixed(RefusalCode::Barred, SSH_FILES));
                }
                Ok(Some(Judged::warning(judgment.dangers, line)))
            }
            _ => Ok(None),
        }
    }

    /// Why text or a key of level 3 may go into its pane without a
    /// question, as far as the executor proves it in time; `None` for every
    /// other call, and where nothing is proven (the user is asked then).
    ///
    /// There is one proof: the shell of the pane waits at its prompt. That
    /// the program there takes pasted text is none (finding P3 of the fifth
    /// review: any inline dialog has the mode on and takes "y" from a paste
    /// as from a key). It is the way the text goes in: as a paste, which a
    /// line editor inserts as it is, and never as keys, which it could act
    /// on. A shell without that mode is asked for, and so is a key that
    /// does more at a prompt than move or edit.
    async fn unasked(&self, tool: &Tool) -> Option<Unasked> {
        // The user lets clients talk to one agent in this pane, and that
        // agent is proven to read the terminal: the one proof that also lets
        // Enter and a text with line breaks through. It never holds together
        // with the proof below, which needs the shell at its prompt.
        if self.talking_lets(tool).await {
            return Some(Unasked::Talking);
        }
        if !types_into_pane(tool) {
            return None;
        }
        let pane = tool.pane()?;
        if self.state().is_in_doubt(pane) {
            return None;
        }
        let patience = self.state().remotes_patience;
        let way = match tool {
            Tool::WriteText { .. } => {
                if !self.takes_a_paste(pane, patience).await {
                    return None;
                }
                Unasked::Paste
            }
            Tool::SendKey { key, .. } if key.is_inert_at_a_prompt() => Unasked::Prompt,
            _ => return None,
        };
        let waits = timeout(patience, self.executor.shell_waits(pane))
            .await
            .ok()
            .flatten();
        (waits == Some(true)).then_some(way)
    }

    /// Whether text can go into the pane as a marked paste: the program
    /// asked for that (bracketed paste) and is not on the alternate screen,
    /// and no agent was found in the pane (finding N8 of the fourth
    /// review). What the executor does not tell in time, and agents the
    /// window has not told yet, count against it.
    async fn takes_a_paste(&self, pane: u64, patience: Duration) -> bool {
        let agent = {
            let agents = self.agents.borrow();
            !agents.told || agents.agents.iter().any(|agent| agent.pane.0 == pane)
        };
        if agent {
            return false;
        }
        let bracketed = timeout(patience, self.executor.bracketed_paste(pane))
            .await
            .ok()
            .flatten();
        if bracketed != Some(true) {
            return false;
        }
        let alternate = timeout(patience, self.executor.alternate_screen(pane))
            .await
            .ok()
            .flatten();
        alternate == Some(false)
    }

    /// The line at the cursor of a pane as the executor tells it now, or
    /// `None` if it does not in time.
    async fn line_at_cursor(&self, pane: u64) -> Option<String> {
        let patience = self.state().remotes_patience;
        timeout(patience, self.executor.cursor_line(pane))
            .await
            .ok()
            .flatten()
    }

    /// After the user's yes, right before the call is carried out: whether
    /// what the question was about still stands. The question stood for a
    /// while, and meanwhile a client may have written into the pane, or a
    /// program may have started there.
    ///
    /// - Enter, and text with keys: the line at the cursor is read again
    ///   and has to be the one that was judged and shown, to the byte.
    ///   Otherwise the user confirmed another line than would run.
    /// - A command: the shell has to wait at its prompt still.
    ///
    /// What happens between this look and the bytes reaching the pane is
    /// not seen; that is a moment, not the minutes a question may stand.
    async fn still_as_asked(&self, tool: &Tool, line: Option<&str>) -> Result<(), Refusal> {
        match tool {
            Tool::SendEnter { pane } => {
                if self.line_at_cursor(*pane).await.as_deref() != line {
                    return Err(fixed(RefusalCode::NotConfirmed, LINE_CHANGED));
                }
            }
            Tool::WriteText { pane, .. } if tool.level() == Level::Run => {
                if self.line_at_cursor(*pane).await.as_deref() != line {
                    return Err(fixed(RefusalCode::NotConfirmed, LINE_CHANGED));
                }
            }
            Tool::RunCommand { pane, .. } => {
                let patience = self.state().remotes_patience;
                let waits = timeout(patience, self.executor.shell_waits(*pane))
                    .await
                    .ok()
                    .flatten();
                if waits != Some(true) {
                    return Err(fixed(RefusalCode::Invalid, NOT_AT_PROMPT));
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// `Tool::WaitFor`, after every check: waits for the condition, for
    /// the time or for the pane to go. Woken by [`Gate::ring`] alone.
    ///
    /// Cancel safe: dropping the future frees the place of the wait.
    async fn wait(
        &self,
        record: &Record,
        id: u64,
        tool: &Tool,
        pane: u64,
        until: WaitUntil,
        timeout_ms: u64,
    ) -> Result<ServerMessage, Refusal> {
        let _place = self.take_wait(&record.client)?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        // Subscribed before the first look: whatever changes after it
        // wakes the wait.
        let mut bell = self.agents.subscribe();
        let mut first: Option<Option<AgentState>> = None;
        let (met, agent) = loop {
            self.still_waits_on(tool, pane)?;
            let isolated = self.isolated();
            let agent = {
                let agents = bell.borrow_and_update();
                told_agents(
                    &agents.agents,
                    |other| isolated.contains(&other),
                    |other| !agents.remote.contains(&other),
                )
                .remove(&pane)
            };
            let state = agent.as_ref().map(|agent| agent.state);
            let at_call = *first.get_or_insert(state);
            let met = match until {
                WaitUntil::Change => state != at_call,
                WaitUntil::Working => state == Some(AgentState::Working),
                WaitUntil::Waiting => state == Some(AgentState::Waiting),
                WaitUntil::Done => state == Some(AgentState::Done),
            };
            if met {
                break (true, agent);
            }
            tokio::select! {
                rung = bell.changed() => {
                    // The sender lives as long as the gate; if it is gone
                    // nothing will change any more.
                    if rung.is_err() {
                        break (false, agent);
                    }
                }
                () = sleep_until(deadline) => break (false, agent),
            }
        };
        // As for every tool: access, the level and the pane once more,
        // right before the answer.
        self.check_call(record.connection, tool).await?;
        self.still_waits_on(tool, pane)?;
        Ok(ServerMessage::Waited {
            id,
            pane,
            met,
            agent,
        })
    }

    /// Whether a wait on this pane may go on: access and the level are on,
    /// and the pane is neither isolated nor closed. Refused like a pane
    /// that does not exist otherwise.
    fn still_waits_on(&self, tool: &Tool, pane: u64) -> Result<(), Refusal> {
        self.admit(tool)?;
        let closed = self.state().closed.contains(&pane);
        if closed || self.is_isolated(pane) {
            return Err(fixed(RefusalCode::UnknownPane, UNKNOWN_PANE));
        }
        Ok(())
    }

    /// Takes the place of one wait for this client, or refuses if it or
    /// all clients together have as many as they may.
    fn take_wait(&self, client: &ClientInfo) -> Result<WaitPlace<'_>, Refusal> {
        let key = (client.role.name(), client.name.clone());
        let mut state = self.state();
        let mine = state.waits.get(&key).copied().unwrap_or(0);
        if mine >= MAX_WAITS_PER_CLIENT || state.waits_all >= MAX_WAITS_ALL_CLIENTS {
            return Err(fixed(RefusalCode::RateLimited, TOO_MANY_WAITS));
        }
        *state.waits.entry(key.clone()).or_default() += 1;
        state.waits_all += 1;
        Ok(WaitPlace { gate: self, key })
    }

    /// `Tool::CurrentAccess`: the levels as they are now, each tool in its
    /// plain form with its level, whether that level is on and whether
    /// Mimir may ask the user first, and the panes that let simple commands
    /// run unasked (never an isolated one). Nothing of a rule, a permission
    /// or the developer mode.
    fn current_access(&self, connection: u64, id: u64) -> ServerMessage {
        let mut settings = self.settings();
        // As far as they go for the client that asks.
        settings.levels = self.levels_on(connection, settings.levels);
        let tools = Tool::NAMES
            .iter()
            .copied()
            .filter_map(Tool::plain)
            .map(|tool| {
                let level = tool.level();
                ToolAccess {
                    tool: tool.name().to_owned(),
                    level,
                    allowed: settings.enabled && settings.levels.allows(level),
                    asks: tool.may_ask(),
                }
            })
            .collect();
        ServerMessage::Access {
            id,
            levels: settings.levels,
            tools,
            simple_commands_unasked: self.unasked_for_clients().into_iter().collect(),
            auto_mode: self.auto_for_clients().into_iter().collect(),
        }
    }

    /// `Tool::ListPaneRights`: for each pane a client may see, whether
    /// simple commands run unasked there, its own highest level if it has
    /// one, and how many permissions the user gave for it, and how many
    /// panes are kept from clients. The same
    /// panes, and the same number, as [`Gate::list`] tells.
    async fn pane_rights(&self, id: u64) -> Result<ServerMessage, Refusal> {
        let all = self.executor.panes().await.map_err(from_executor)?;
        // Looked up after the executor has answered, as for the list.
        let hidden = self.isolated();
        let unasked = self.unasked_for_clients();
        let auto_mode = self.auto_for_clients();
        let mut given = self.pane_permissions();
        let levels = self.pane_levels();
        let capped = self.caps_every_pane();
        let (approval_sets, mut sets_on) = self.sets_for_clients();
        if !self.standing_counts() {
            // What rests allows nothing: a client is told what holds.
            given.clear();
            sets_on.clear();
        }
        let total = all.len();
        let panes: Vec<PaneRights> = all
            .into_iter()
            .map(|info| info.pane)
            .filter(|pane| !hidden.contains(pane))
            .map(|pane| PaneRights {
                pane,
                highest: if capped {
                    Some(Level::Read)
                } else {
                    levels.get(&pane).copied()
                },
                simple_commands_unasked: unasked.contains(&pane),
                auto_mode: auto_mode.contains(&pane),
                permissions: given
                    .get(&pane)
                    .map_or(0, |given| u32::try_from(given.len()).unwrap_or(u32::MAX)),
                approval_sets: sets_on.remove(&pane).unwrap_or_default(),
            })
            .collect();
        let isolated = u32::try_from(total - panes.len()).unwrap_or(u32::MAX);
        Ok(ServerMessage::PaneRights {
            id,
            panes,
            isolated,
            approval_sets,
        })
    }

    /// The panes in a box, if the core says so in time: a word for the client,
    /// on which nothing here hangs.
    async fn boxed_for_clients(&self) -> Vec<u64> {
        let patience = self.state().remotes_patience;
        let told = timeout(patience, self.executor.boxed_panes()).await;
        told.unwrap_or_default()
    }

    /// `Tool::ListPanes`: the panes without the isolated ones, and how many
    /// of those there are. A folder that is not named by an id of the
    /// store's form is left out of a pane: nothing else reaches a client
    /// as the id of a folder.
    async fn list(&self, id: u64) -> Result<ServerMessage, Refusal> {
        let all = self.executor.panes().await.map_err(from_executor)?;
        let in_boxes = self.boxed_for_clients().await;
        // Looked up after the executor has answered: a pane the user
        // isolated in the meantime is left out as well.
        let isolated = self.isolated();
        // Said by the core from its own switch, whatever the window said.
        let unasked = self.unasked_for_clients();
        let total = all.len();
        let panes: Vec<PaneInfo> = all
            .into_iter()
            .filter(|info| !isolated.contains(&info.pane))
            .map(|mut info| {
                info.simple_commands_unasked = unasked.contains(&info.pane);
                if info
                    .folder
                    .as_deref()
                    .is_some_and(|folder| !is_profile_id(folder))
                {
                    info.folder = None;
                }
                info
            })
            .collect();
        let hidden = total - panes.len();
        // Of the panes that are told, from the gate's own switch.
        let auto = self.auto_for_clients();
        let auto_mode = panes
            .iter()
            .map(|info| info.pane)
            .filter(|pane| auto.contains(pane))
            .collect();
        let boxed = panes
            .iter()
            .map(|info| info.pane)
            .filter(|pane| in_boxes.contains(pane))
            .collect();
        Ok(ServerMessage::Panes {
            id,
            panes,
            isolated: u32::try_from(hidden).unwrap_or(u32::MAX),
            auto_mode,
            boxed,
        })
    }
}

impl Service for Gate {
    fn hello(
        &self,
        protocol: u32,
        role: &str,
        name: &str,
    ) -> Result<(ClientInfo, ServerMessage), ServerMessage> {
        let name = clean_name(name);
        let test_mode = self.state().test_clients;
        let known = Role::from_name(role).filter(|role| role.is_for_clients(test_mode));
        // Every hello is an entry in the log: they have a limit too.
        let (room, noted) = {
            let now = (self.clock)();
            let mut state = self.state();
            let room = state.hellos.has_room(now, HELLOS);
            if room {
                state.hellos.count(now, HELLOS);
            }
            (room, room || is_due(&mut state.hellos_noted, now))
        };
        let settings = self.settings();
        let admitted = if !room {
            Err(fixed(RefusalCode::RateLimited, TOO_MANY_HELLOS))
        } else if !settings.enabled {
            Err(fixed(RefusalCode::Disabled, DISABLED))
        } else if protocol != PROTOCOL {
            Err(fixed(RefusalCode::Protocol, WRONG_PROTOCOL))
        } else {
            known.ok_or_else(|| fixed(RefusalCode::Protocol, WRONG_ROLE))
        };
        let entry = |outcome| AuditEntry {
            time: (self.clock)(),
            role: known.map_or(UNKNOWN_ROLE, Role::name),
            client: name.clone(),
            tool: HELLO,
            level: None,
            pane: None,
            profile: None,
            key: None,
            size: None,
            address: None,
            allowed_by: None,
            named: false,
            outcome,
            local_port: None,
            remote_port: None,
            ssh_key: None,
        };
        match admitted {
            Err(refusal) => {
                // Refused either way; an entry that cannot be written is
                // counted. Of those over the limit only one in a while.
                if noted {
                    self.audit
                        .record_or_count(&entry(AuditOutcome::Refused(refusal.code)));
                }
                Err(refused(None, refusal))
            }
            Ok(role) => {
                // No client without its entry.
                if self.audit.record(&entry(AuditOutcome::Allowed)).is_err() {
                    return Err(refused(None, fixed(RefusalCode::Busy, HELLO_NOT_RECORDED)));
                }
                Ok((
                    ClientInfo { role, name },
                    ServerMessage::Welcome {
                        protocol: PROTOCOL,
                        levels: settings.levels,
                        guide: Self::guide().to_owned(),
                    },
                ))
            }
        }
    }

    fn hello_from<'a>(
        &'a self,
        knock: &'a Knock<'a>,
    ) -> Reply<'a, Result<(ClientInfo, ServerMessage), ServerMessage>> {
        Box::pin(self.answer_knock(knock))
    }

    fn no_hello(&self) {
        self.note_no_hello();
    }

    fn no_place(&self, connection: u64, client: &ClientInfo) -> ServerMessage {
        self.refuse_for_place(connection, client)
    }

    fn ended(&self, connection: u64) -> Reply<'_, ()> {
        Box::pin(self.until_client_is_gone(connection))
    }

    fn call<'a>(&'a self, client: &'a ClientInfo, id: u64, tool: Tool) -> Reply<'a, ServerMessage> {
        self.call_from(0, client, id, tool)
    }

    fn gave_way(&self, connection: u64, client: &ClientInfo) {
        self.note_gave_way(connection, client);
    }

    fn left(&self, connection: u64) {
        let mut state = self.state();
        state
            .pane_allowed
            .retain(|allowed| allowed.to.connection != connection);
        // Its questions that stand without a call, and the yeses to them.
        state.void_questions_of(connection);
        state.own_forwards.left(connection);
        state.clients.left(connection);
    }

    fn call_from<'a>(
        &'a self,
        connection: u64,
        client: &'a ClientInfo,
        id: u64,
        tool: Tool,
    ) -> Reply<'a, ServerMessage> {
        self.answer_call(connection, client, id, tool, None)
    }

    fn call_telling<'a>(
        &'a self,
        connection: u64,
        client: &'a ClientInfo,
        id: u64,
        tool: Tool,
        told: AskedNotice,
    ) -> Reply<'a, ServerMessage> {
        self.answer_call(connection, client, id, tool, Some(told))
    }
}

impl Gate {
    /// The one answer to a call. `told`: whom to tell when the user is asked.
    fn answer_call<'a>(
        &'a self,
        connection: u64,
        client: &'a ClientInfo,
        id: u64,
        tool: Tool,
        told: Option<AskedNotice>,
    ) -> Reply<'a, ServerMessage> {
        Box::pin(async move {
            // A refusal for the level names the level the call needs; that
            // is the call's own, and tells nothing of a pane.
            let needs = tool.level();
            self.decide(connection, client, id, tool, told)
                .await
                .unwrap_or_else(|refusal| {
                    let level = (refusal.code == RefusalCode::Level).then_some(needs);
                    ServerMessage::Refused {
                        id: Some(id),
                        code: refusal.code,
                        message: refusal.message,
                        level,
                    }
                })
        })
    }
}

/// Mimir's fixed guide for an agent that drives it.
const GUIDE: &str = include_str!("guide.md");

/// The agents of the panes as a client may be told them: the one rule for
/// `list_panes`, `read_inbox` and every other tool that tells what an
/// agent does. `agents` are the agents as the core reported them, with
/// their directories; `is_isolated` says which panes are isolated and
/// `is_local` which run on this machine.
///
/// - The agent of an isolated pane is left out.
/// - A state from the hooks of the agent in a pane on this machine is told
///   as it is: the core proves such hooks for their pane by the process
///   that sent them (`docs/SPEC.md`, "Hooks als erste Quelle").
/// - Every other state is told as `AgentState::Unknown`, without what it
///   waits for and without subagents: one read from a session file, which
///   the agent of another pane, an isolated one included, may have
///   written, and one from the hooks of an SSH host, which any process of
///   the user there could send. Always, to every client, whether there are
///   isolated panes or not (owner's decision D11 with finding G11): a
///   state that is told as unknown only where an isolated agent could be
///   behind it tells, by the difference, where one works.
///
/// The agent itself (its kind) is told for every pane that is not
/// isolated: it comes from the processes of the pane.
pub fn told_agents<'a>(
    agents: impl IntoIterator<Item = &'a PaneAgent>,
    is_isolated: impl Fn(u64) -> bool,
    is_local: impl Fn(u64) -> bool,
) -> BTreeMap<u64, AgentStatus> {
    agents
        .into_iter()
        .filter(|agent| !is_isolated(agent.pane.0))
        .map(|agent| {
            let proven = agent.from_hooks && is_local(agent.pane.0);
            let status = if proven {
                AgentStatus {
                    kind: agent.kind,
                    state: agent.state,
                    waits_for: agent.waits_for,
                    subagents: agent.subagents,
                    from_hooks: agent.from_hooks,
                }
            } else {
                AgentStatus {
                    kind: agent.kind,
                    state: AgentState::Unknown,
                    waits_for: None,
                    subagents: 0,
                    from_hooks: false,
                }
            };
            (agent.pane.0, status)
        })
        .collect()
}

/// What the log says about a call: fixed words and numbers, taken from the
/// call before anything happens to it, and the client with its name cleaned
/// once more, in case a server built a `ClientInfo` by hand.
struct Record {
    /// The connection the call came over, zero for none. Not in the log.
    connection: u64,
    client: ClientInfo,
    tool: &'static str,
    level: u8,
    pane: Option<u64>,
    /// The profile the call names, if it names one by an id. What has
    /// not the form of an id is not taken into the log.
    profile: Option<String>,
    /// The key a `Tool::SendKey` sends. A key is no secret and no content:
    /// the list of keys is closed, so the log names it.
    key: Option<&'static str>,
    /// The text size a `Tool::SetTextSize` chooses, if it is one of
    /// `TEXT_SIZES`. Any other number is refused and not taken into the
    /// log.
    size: Option<u32>,
    /// Where the address leads that the call opens or was refused to open.
    address: Option<LoggedAddress>,
    /// The port here of a forward the call opens or ends, if it is one a
    /// forward may have.
    local_port: Option<u16>,
    /// The port there of a forward the call opens, if it is one.
    remote_port: Option<u16>,
    /// `"pane"` or the id of the rule that let the call through.
    allowed_by: Option<String>,
    /// The same, only where it is a standing approval of the user's. Not in
    /// the log.
    approved_by: Option<String>,
    /// The call gives the pane it opens a name: set once the name is
    /// cleaned, so a name of which nothing is left, or one refused for its
    /// length, is none. Never the name.
    named: bool,
    /// Whom to tell when the user is asked about the call. Not in the log.
    told: Mutex<Option<AskedNotice>>,
    /// The user's yes to this very call from before it was made
    /// (`auto_mode::asked`).
    answered: Option<auto_mode::Answered>,
}

/// Remembers who opened a pane, until it is closed.
fn count_pane(state: &Mutex<State>, by: (&'static str, String), pane: u64) {
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    if !state.closed.contains(&pane) {
        state.client_panes.insert(pane, by);
    }
}

/// How a stored profile stands for AI clients ([`Gate::standing`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProfileStanding {
    /// It says it is no server, and where there is a vault its entry
    /// carries its seal: its host is reached as the levels allow.
    Reachable,
    /// It says it is a server, or its entry cannot be read or would not
    /// pass the check.
    Server,
    /// It says it is no server, and its seal is missing or cannot be
    /// checked (also while the vault is locked): it counts as a server
    /// until the seal reads.
    WithoutSeal,
    /// The store has no live entry of this id: never there, deleted, or
    /// only its tombstone. Nothing says what it is for.
    Absent,
}

impl ProfileStanding {
    /// Whether what lives on its host (a pane, a forward) is kept from
    /// clients: everything but a profile that is reachable. A pane whose
    /// profile is gone is kept like one of a server: whoever deletes the
    /// entry does not release what its seal was holding.
    fn keeps_from_clients(self) -> bool {
        self != Self::Reachable
    }

    /// Whether only a seal keeps it from clients: the window marks such a
    /// pane as locked until the vault is open, and it is reachable again
    /// the moment its seal reads.
    fn only_by_seal(self) -> bool {
        self == Self::WithoutSeal
    }
}

/// Whether a pane brought back from the remembered session in the entry
/// `entry` may reach clients under this reading of the seals: without a
/// vault always (as before seals: the window brought it back because its
/// entry said it was not isolated); with the vault open only while the
/// entry, as it stands now, says it is not isolated and carries its seal;
/// otherwise never.
fn session_released(reading: &Reading, store: Option<&Store>, entry: &str) -> bool {
    match reading {
        Reading::Unsealed => return true,
        Reading::Withheld(_) => return false,
        Reading::Open(_) | Reading::Held(_) => {}
    }
    let Some(store) = store else {
        return false;
    };
    // One read: the mark and the seal of the same value.
    match reading.entry(store, seal::SESSION_KIND, entry) {
        Ok(Some(read)) => read
            .counted()
            .is_some_and(|value| value.get("isolated") == Some(&serde_json::Value::Bool(false))),
        _ => false,
    }
}

/// The switches of panes in the store, sealed or not, each from one read of
/// its entry with whether it counts under this reading ([`Verified`]). An
/// entry Mimir could not have written, or that says "off", is left out: no
/// entry means that every command asks.
fn stored_switches(store: &Store, reading: &Reading) -> Vec<(SwitchValue, Verified)> {
    reading
        .entries(store, SWITCH_KIND)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|read| {
            let kept = read
                .shown_as::<SwitchValue>()
                .filter(SwitchValue::is_sound)?;
            Some((kept, read))
        })
        .collect()
}

/// The developer mode kept in the store, with the id of its entry: the
/// newest live entry that reads as one.
fn stored_developer(store: &Store) -> Option<(String, DeveloperMode)> {
    read_developer(store, &Reading::Unsealed).map(|(read, mode)| (read.id().to_owned(), mode))
}

/// The developer mode kept in the store under this reading of the seals:
/// the newest live entry that reads as one, read once, with the mode parsed
/// from the very value its seal was checked over.
fn read_developer(store: &Store, reading: &Reading) -> Option<(Verified, DeveloperMode)> {
    reading
        .entries(store, DEVELOPER_KIND)
        .ok()?
        .into_iter()
        .filter_map(|read| {
            let mode = read.shown_as::<DeveloperMode>()?;
            Some((read, mode))
        })
        .max_by_key(|(read, _)| (read.modified(), read.id().to_owned()))
}

/// What the audit log calls the user confirming an entry on the page "AI",
/// and taking one away there (`crate::audit::SEAL_ACTIONS`).
pub const SEAL_CONFIRMED: &str = "seal_confirmed";
pub const SEAL_DISCARDED: &str = "seal_discarded";

/// What kind of entry the page "AI" lists for the user to confirm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SealedKind {
    /// An approval rule without its seal: it allows nothing.
    Rule,
    /// The developer mode, on without its seal: it is off.
    Developer,
    /// The switch "simple commands without a question" of the pane that
    /// shows a session, on without its seal: every command there asks.
    PaneSwitch,
    /// An SSH profile without its seal: it counts as a server.
    Profile,
    /// An SSH profile whose seal is of the form of before 22 December 2026
    /// and holds over the fields it covered then: since then the seal also
    /// covers how it logs in, what it lets the host do and what its hooks
    /// check and record (the third review, M10). It counts as a server
    /// until the user confirms it once; nobody has to have changed it.
    ProfileOlderSeal,
    /// An SSH profile whose seal is of the form of 22 December 2026: it
    /// holds and the profile counts, but its name and the switch of its
    /// hooks are not covered ([`seal::Cover::Earlier`]). Confirming it
    /// seals them as well.
    ProfilePartSeal,
    /// A remembered session that is not isolated, without its seal: it
    /// comes back isolated.
    Session,
    /// A remembered session whose seal says it is isolated, while its
    /// entry is gone or says something else: changed or removed outside
    /// the window. It stays isolated (the third review, M6).
    SessionRemoved,
    /// One of the user's patterns that nobody sealed. It holds all the
    /// same.
    Pattern,
    /// One of the user's patterns whose removal was not the user's in the
    /// window: it holds still.
    PatternRemoved,
    /// The highest level of a pane that nobody sealed. It holds all the
    /// same: it only takes rights away.
    PaneLevel,
    /// The highest level of a pane that is open, whose entry was removed or
    /// changed outside the window while its seal stands: the lower of the
    /// two holds.
    PaneLevelRemoved,
    /// A set of approvals without its seal: it allows nothing.
    ApprovalSet,
    /// The sets the user chose for the pane that shows a session, without
    /// their seal: none is on there.
    PaneSets,
    /// An entry of the sets chosen for a pane that does not say whose choice
    /// it holds, or does not read at all: it could be anybody's, so no set
    /// is on in any pane. It can only be taken away.
    PaneSetsUnread,
    /// A bar list of the checking hook that nobody sealed. It holds all the
    /// same: it only takes away.
    BarList,
    /// A bar list whose entry was removed or changed outside the window
    /// while its seal stands: what the seal keeps holds beside it.
    BarListRemoved,
    /// The checking hook of this machine is to decide nothing but a bar
    /// list, without its seal: it asks at dangers.
    LocalHookMode,
    /// A settings preset of the user's without its seal: it cannot be
    /// applied.
    Preset,
}

impl SealedKind {
    /// The kind of the entries in the store this is about.
    fn store_kind(self) -> &'static str {
        match self {
            SealedKind::Rule => RULE_KIND,
            SealedKind::Developer => DEVELOPER_KIND,
            SealedKind::PaneSwitch => SWITCH_KIND,
            SealedKind::Profile | SealedKind::ProfileOlderSeal | SealedKind::ProfilePartSeal => {
                seal::PROFILE_KIND
            }
            SealedKind::Session | SealedKind::SessionRemoved => seal::SESSION_KIND,
            SealedKind::Pattern | SealedKind::PatternRemoved => DANGER_KIND,
            SealedKind::PaneLevel | SealedKind::PaneLevelRemoved => PANE_LEVEL_KIND,
            SealedKind::ApprovalSet => SET_KIND,
            SealedKind::PaneSets | SealedKind::PaneSetsUnread => PANE_SETS_KIND,
            SealedKind::BarList | SealedKind::BarListRemoved => BAR_KIND,
            SealedKind::LocalHookMode => LOCAL_MODE_KIND,
            SealedKind::Preset => PRESET_KIND,
        }
    }
}

/// Whether taking such an entry away on the page "AI" gives something: what
/// only takes from clients and agents goes, or an older word is written over
/// a newer entry that may take more. Every kind is named, so that a new one
/// does not compile without a decision.
fn gives_when_discarded(kind: SealedKind) -> bool {
    match kind {
        SealedKind::Pattern
        | SealedKind::PatternRemoved
        | SealedKind::PaneLevel
        | SealedKind::PaneLevelRemoved
        | SealedKind::PaneSetsUnread
        | SealedKind::BarList
        | SealedKind::BarListRemoved => true,
        SealedKind::Rule
        | SealedKind::Developer
        | SealedKind::PaneSwitch
        | SealedKind::Profile
        | SealedKind::ProfileOlderSeal
        | SealedKind::ProfilePartSeal
        | SealedKind::Session
        | SealedKind::SessionRemoved
        | SealedKind::ApprovalSet
        | SealedKind::PaneSets
        | SealedKind::Preset
        | SealedKind::LocalHookMode => false,
    }
}

/// What confirming the sets of a pane would switch on: its name alone would
/// read like a seal that was lost (finding L1 of the review of 24 December
/// 2026 of what had landed). Every part came from a file: data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchesOn {
    /// Each set by its id, with its name; `None` where there is none.
    pub sets: Vec<(String, Option<String>)>,
    /// What the profile of the host is called, or its id where no profile
    /// has it; `None` for a session on this machine.
    pub host: Option<String>,
}

/// An entry the page "AI" lists for the user to confirm or take away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unconfirmed {
    pub kind: SealedKind,
    /// The id of its entry.
    pub id: String,
    /// What it is, as its entry says: the tool, host or words of a rule,
    /// `ssh` for the developer mode with that switch, the name of a
    /// profile, the name of a session, the words of a pattern. Read from a
    /// file anybody of the user's could have written: data.
    pub what: String,
    /// For a profile: what its seal would vouch for, as the page shows it
    /// beside its name (finding M2 of the third review). `None` for every
    /// other kind, whose `what` says all of it.
    pub profile: Option<ProfileShown>,
    /// For the sets of a pane: which it would switch on, and where. `None`
    /// for every other kind.
    pub switches_on: Option<SwitchesOn>,
    /// The bar list the entry names, for the mode of this machine's hook and
    /// for a profile. One that does not stand is to be confirmed first.
    pub list: Option<NamedList>,
    /// What that list said when this was read, where it stood.
    list_says: Option<serde_json::Value>,
    /// What was sealed for this entry before, against what it says now
    /// (finding P16 of the fifth review): the page marks what changed.
    pub before: SealedBefore,
    /// The part of the entry the seal is made over, from the same read as
    /// everything above: what [`Gate::confirm`] seals, and only while the
    /// entry still says exactly this.
    content: serde_json::Value,
}

impl Unconfirmed {
    /// An entry as a page shows it without a content of its own: for a
    /// page made in a test. [`Gate::confirm`] confirms none of them.
    pub fn new(kind: SealedKind, id: String, what: String) -> Self {
        Self {
            kind,
            id,
            what,
            profile: None,
            switches_on: None,
            list: None,
            list_says: None,
            before: SealedBefore::Unknown,
            content: serde_json::Value::Null,
        }
    }

    /// The same entry with the bar list it names, as that stands.
    fn naming(mut self, list: Option<(NamedList, Option<serde_json::Value>)>) -> Self {
        (self.list, self.list_says) = match list {
            Some((list, says)) => (Some(list), says),
            None => (None, None),
        };
        self
    }

    /// The same entry with what its seal kept, as this reading of the seals
    /// has it.
    fn compared(mut self, reading: &Reading, kind: &str) -> Self {
        self.before = match reading {
            Reading::Open(opened) => match opened.kept_of(kind, &self.id) {
                Some(kept) => SealedBefore::Kept(changed_fields(&kept, &self.content)),
                None if opened.has_seal(kind, &self.id) => SealedBefore::Unknown,
                None => SealedBefore::Never,
            },
            _ => SealedBefore::Unknown,
        };
        self
    }

    /// An entry of `kind` with the value it was read with; the seal would
    /// be made over [`seal::sealed_content`] of it.
    fn of(kind: SealedKind, id: String, what: String, value: &serde_json::Value) -> Self {
        let sealed_kind = kind.store_kind();
        let content = seal::sealed_content(sealed_kind, value);
        let profile = (sealed_kind == seal::PROFILE_KIND).then(|| ProfileShown::of(&content));
        Self {
            kind,
            id,
            what,
            profile,
            switches_on: None,
            list: None,
            list_says: None,
            before: SealedBefore::Unknown,
            content,
        }
    }

    /// The part of the entry the seal would be made over, as it was read
    /// for this list.
    pub fn content(&self) -> &serde_json::Value {
        &self.content
    }

    /// An entry of a bar list that is none Mimir could use: no name, no rule,
    /// too many of them, or something else in it. It cannot be confirmed (its
    /// seal would vouch for a list that can be neither used nor changed), only
    /// taken away or put back.
    pub fn is_no_list(&self) -> bool {
        matches!(self.kind, SealedKind::BarList | SealedKind::BarListRemoved)
            && !self.content.is_null()
            && crate::bar_sets::BarValue::sound_in(&self.content).is_none()
    }

    /// Whether a yes to it can mean anything: not to a bar list that is none
    /// ([`Unconfirmed::is_no_list`]), nor to a choice of sets nobody can
    /// read.
    pub fn may_be_confirmed(&self) -> bool {
        !self.is_no_list() && self.kind != SealedKind::PaneSetsUnread
    }

    /// Whether the store still holds the entry with the very content shown,
    /// sealed or not.
    fn is_still_said(&self, store: &Store) -> bool {
        let kind = self.kind.store_kind();
        live_value(store, kind, &self.id)
            .is_some_and(|now| seal::sealed_content(kind, &now) == self.content)
    }

    /// A choice of sets whose seal was made for another session than the
    /// entry names now. Whatever the user answers, the choice of that other
    /// session holds again, and the page says so.
    pub fn is_of_other_session(&self) -> bool {
        let tells =
            |field: &ChangedField| ["profile", "session", "created"].contains(&field.name.as_str());
        self.kind == SealedKind::PaneSets
            && matches!(&self.before, SealedBefore::Kept(changed) if changed.iter().any(tells))
    }
}

/// What is known of the seal an entry had, for the user who is to confirm
/// it as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SealedBefore {
    /// No seal was ever made for an entry of this id, or it was dropped.
    Never,
    /// There is a seal, and what it was made over is not kept with it (one
    /// from before profiles kept it), or nothing can be told of it: which
    /// fields changed cannot be said.
    Unknown,
    /// What was sealed is known: every field that differs now. Empty if
    /// none does.
    Kept(Vec<ChangedField>),
}

/// A field of an entry that says something else than what was sealed.
/// Name and values as they stand in the entry and in the seals: data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedField {
    pub name: String,
    /// What was sealed; `None` where it was not set.
    pub sealed: Option<String>,
    /// What the entry says now; `None` where it is not set.
    pub now: Option<String>,
}

/// The fields in which `now` differs from what was sealed, sorted by their
/// names. A field that is missing and one that is null say the same. A
/// field that holds fields of its own (a jump host, how a profile logs in)
/// is compared field by field, as `jump.key_path`: named whole, a changed
/// key of a jump host would read as the same jump host. The hops of a chain
/// are named by their number, as `jump.2.key_path`.
fn changed_fields(sealed: &serde_json::Value, now: &serde_json::Value) -> Vec<ChangedField> {
    let mut found = Vec::new();
    let (sealed, now) = hops::numbered(sealed, now);
    compare_fields("", &sealed, &now, &mut found);
    found
}

/// Adds what differs between two values of the field `name`, or of the
/// whole entry for an empty name.
fn compare_fields(
    name: &str,
    sealed: &serde_json::Value,
    now: &serde_json::Value,
    found: &mut Vec<ChangedField>,
) {
    if sealed == now {
        return;
    }
    if !sealed.is_object() && !now.is_object() {
        found.push(ChangedField {
            name: name.to_owned(),
            sealed: field_text(Some(sealed)),
            now: field_text(Some(now)),
        });
        return;
    }
    let names: BTreeSet<&String> = [sealed, now]
        .into_iter()
        .filter_map(|value| value.as_object())
        .flat_map(|fields| fields.keys())
        .collect();
    let nothing = serde_json::Value::Null;
    for field in names {
        let whole = if name.is_empty() {
            field.clone()
        } else {
            format!("{name}.{field}")
        };
        compare_fields(
            &whole,
            sealed.get(field).unwrap_or(&nothing),
            now.get(field).unwrap_or(&nothing),
            found,
        );
    }
}

/// A field as text; `None` where it is missing or null.
fn field_text(value: Option<&serde_json::Value>) -> Option<String> {
    match value? {
        serde_json::Value::Null => None,
        serde_json::Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

/// `user@host:port` of a profile or a jump host, or `host:port` without a
/// user.
fn place_words(value: &serde_json::Value) -> String {
    let host = field_text(value.get("host")).unwrap_or_default();
    let port = field_text(value.get("port")).unwrap_or_default();
    match field_text(value.get("user")).filter(|user| !user.is_empty()) {
        Some(user) => format!("{user}@{host}:{port}"),
        None => format!("{host}:{port}"),
    }
}

/// What the seal of a profile vouches for, as the page "AI" shows it before
/// the user confirms it: what it is for, where it leads, through which jump
/// host, and what its agents are. Every part as its entry says it, read
/// from a file anybody of the user's could have written: data.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProfileShown {
    /// The word of what it is for (`agent_host`, `server`); `None` where
    /// nothing was chosen.
    pub purpose: Option<String>,
    /// `user@host:port`, or `host:port` without a user.
    pub target: String,
    /// The jump hosts as `user@host:port`, in the order of the way: every
    /// one, as the confirmation seals the whole way.
    pub jumps: Vec<String>,
    /// The word of what its agents are (`personal`, `autonomous`); `None`
    /// where the entry leaves it out (personal).
    pub agents: Option<String>,
    /// Every other field the seal is made over that the entry sets (how it
    /// logs in, with which key and secret, what the host may do, what its
    /// hooks check and record: [`seal::PROFILE_SEALED`]), by its name in
    /// the entry and its value as written there, in the order of that
    /// list. A confirmation seals these as well, so the page shows them:
    /// a key path or a file of shell settings changed by hand is seen
    /// before it is sealed (findings M2 and M10 of the third review).
    pub also: Vec<(String, String)>,
}

/// The fields of a profile's seal [`ProfileShown`] names on their own;
/// every other one is in [`ProfileShown::also`].
const SHOWN_ON_THEIR_OWN: [&str; 7] = ["agents", "host", "jump", "name", "port", "purpose", "user"];

impl ProfileShown {
    /// From the part of a profile its seal is made over.
    fn of(content: &serde_json::Value) -> Self {
        // An entry leaves out what is off. Hooks that are to check and do
        // not report are named all the same: that is what a planted "off"
        // looks like.
        let unreported = seal::checks_without_reporting(content);
        let also = seal::PROFILE_SEALED
            .iter()
            .filter(|name| !SHOWN_ON_THEIR_OWN.contains(name))
            .filter_map(|name| {
                let value = field_text(content.get(*name)).filter(|value| !value.is_empty());
                let value = match value {
                    None if *name == "hooks" && unreported => "false".to_owned(),
                    value => value?,
                };
                Some(((*name).to_owned(), value))
            })
            .chain(hops::logins_in(content))
            .collect();
        Self {
            purpose: field_text(content.get("purpose")),
            target: place_words(content),
            jumps: hops::hops_in(content)
                .into_iter()
                .map(place_words)
                .collect(),
            agents: field_text(content.get("agents")),
            also,
        }
    }
}

/// The rules in the store, sealed or not, sorted, each from one read of
/// its entry with whether it counts under this reading ([`Verified`]). An
/// entry that is no rule that can be is left out.
fn stored_rules(store: &Store, reading: &Reading) -> Vec<(Rule, Verified)> {
    let Ok(entries) = reading.entries(store, RULE_KIND) else {
        return Vec::new();
    };
    let mut rules: Vec<(Rule, Verified)> = entries
        .into_iter()
        .filter_map(|read| {
            let allows = read.shown_as::<RuleValue>()?.allows()?;
            let rule = Rule {
                id: read.id().to_owned(),
                allows,
            };
            Some((rule, read))
        })
        .collect();
    rules.sort_by(|(a, _), (b, _)| {
        let key = |rule: &Rule| match &rule.allows {
            Allows::Tool(name) => (0, name.clone(), rule.id.clone()),
            Allows::Host(host) => (1, host.clone(), rule.id.clone()),
            Allows::Command(words) => (2, words.join(" "), rule.id.clone()),
        };
        key(a).cmp(&key(b))
    });
    rules
}

/// What a profile is called, for an entry that names it by its id: as its
/// entry says, sealed or not. The id where there is no such profile.
fn called(store: &Store, profile: &str) -> String {
    live_value(store, seal::PROFILE_KIND, profile)
        .as_ref()
        .and_then(|value| {
            let text = |field: &str| value.get(field).and_then(serde_json::Value::as_str);
            text("name")
                .filter(|name| !name.is_empty())
                .or_else(|| text("host"))
                .map(str::to_owned)
        })
        .unwrap_or_else(|| profile.to_owned())
}

/// The profiles without their seal, by their names and with what their
/// seal would vouch for, each from one read.
fn unconfirmed_profiles(store: &Store, reading: &Reading) -> Vec<Unconfirmed> {
    let Ok(entries) = reading.entries(store, seal::PROFILE_KIND) else {
        return Vec::new();
    };
    entries
        .into_iter()
        .filter_map(|read| {
            let value = read.shown_only();
            // A server too: the user's own connect takes its login, its
            // clipboard and its shell settings only with its seal (finding
            // N1 of the fourth review).
            // One sealed before the seal covered its name and the switch of
            // its hooks still counts, and is listed for those two.
            if read.counts() && !read.covered_in_part() {
                return None;
            }
            // Sealed over the fewer fields of before: it waits because the
            // seal covers more now, and the page says so.
            let older = matches!(
                reading,
                Reading::Open(opened) if opened.holds_older(seal::PROFILE_KIND, read.id(), value)
            );
            let kind = if read.covered_in_part() {
                SealedKind::ProfilePartSeal
            } else if older {
                SealedKind::ProfileOlderSeal
            } else {
                SealedKind::Profile
            };
            let name = value
                .get("name")
                .and_then(serde_json::Value::as_str)
                .filter(|name| !name.is_empty())
                .or_else(|| value.get("host").and_then(serde_json::Value::as_str))
                .unwrap_or_default();
            let waits = Unconfirmed::of(kind, read.id().to_owned(), name.to_owned(), value)
                .compared(reading, seal::PROFILE_KIND)
                .naming(NamedList::in_content(store, reading, value));
            Some(waits)
        })
        .collect()
}

/// The remembered sessions of this device that are not isolated and do
/// not carry their seal, by their names. An isolated one hides what it
/// should and needs none.
fn unconfirmed_sessions(store: &Store, reading: &Reading) -> Vec<Unconfirmed> {
    let Ok(entries) = reading.entries(store, seal::SESSION_KIND) else {
        return Vec::new();
    };
    entries
        .into_iter()
        .filter(|read| read.device() == store.device())
        .filter_map(|read| {
            let value = read.shown_only();
            let isolated = value.get("isolated").and_then(serde_json::Value::as_bool);
            if isolated == Some(true) || read.counts() {
                return None;
            }
            let name = value
                .get("session")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            Some(
                Unconfirmed::of(
                    SealedKind::Session,
                    read.id().to_owned(),
                    name.to_owned(),
                    value,
                )
                .compared(reading, seal::SESSION_KIND),
            )
        })
        .collect()
}

/// The live value of an entry, if it has one.
fn live_value(store: &Store, kind: &str, id: &str) -> Option<serde_json::Value> {
    match store.get::<serde_json::Value>(kind, id) {
        Ok(Some(entry)) if entry.deleted.is_none() => entry.value,
        _ => None,
    }
}

/// A remembered session whose seal keeps that it is isolated while its
/// entry is gone, deleted or says something else ([`removed_sessions`]).
struct RemovedSession {
    /// The id of the seal (and of the entry, where there is one).
    id: String,
    /// The name of the session, as the seal keeps it.
    name: String,
    /// The entry as it stands now, from the one read the decision was made
    /// on; `None` if it is gone.
    now: Option<serde_json::Value>,
}

impl RemovedSession {
    /// The session as the page "AI" lists it: with the entry as it stands
    /// now as what a confirmation seals, or without a content where it is
    /// gone, which a confirmation takes as "drop the seal"
    /// ([`Gate::confirm`]).
    fn listed(self) -> Unconfirmed {
        match &self.now {
            Some(value) => Unconfirmed::of(SealedKind::SessionRemoved, self.id, self.name, value),
            None => Unconfirmed {
                kind: SealedKind::SessionRemoved,
                id: self.id,
                what: self.name,
                profile: None,
                switches_on: None,
                list: None,
                list_says: None,
                before: SealedBefore::Unknown,
                content: serde_json::Value::Null,
            },
        }
    }
}

/// The remembered sessions whose seal keeps that they are isolated while
/// their entry is gone, deleted or says something else; not where a live
/// entry of the same name carries a seal of its own, the user's newer word
/// for it. An entry that is gone releases nothing (the third review, M6).
/// Every entry is read once, and whether it carries its seal is checked
/// over that very read ([`Verified`]; finding M1). Nothing while the vault
/// is not open.
fn removed_sessions(store: &Store, reading: &Reading) -> Vec<RemovedSession> {
    let Reading::Open(opened) = reading else {
        return Vec::new();
    };
    let live = reading
        .entries(store, seal::SESSION_KIND)
        .unwrap_or_default();
    let vouched: BTreeSet<&str> = live
        .iter()
        .filter_map(|read| read.counted()?.get("session")?.as_str())
        .collect();
    opened
        .kept(seal::SESSION_KIND)
        .into_iter()
        .filter_map(|(id, kept)| {
            if kept.get("isolated") != Some(&serde_json::Value::Bool(true)) {
                return None;
            }
            let name = kept.get("session")?.as_str()?.to_owned();
            let standing = live.iter().find(|read| read.id() == id);
            if standing.is_some_and(Verified::counts) || vouched.contains(name.as_str()) {
                return None;
            }
            let now = standing.map(|read| read.shown_only().clone());
            Some(RemovedSession { id, name, now })
        })
        .collect()
}

/// What the seals say of the remembered sessions beyond their entries
/// ([`Gate::isolated_by_seal`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IsolatedBySeal {
    /// These sessions, by name, are isolated by their seal: their entry is
    /// gone or says something else. Empty without a vault.
    Known(BTreeSet<String>),
    /// There is a vault and its seals were not read in this run (it was
    /// locked since the start, or they do not read): which session a seal
    /// keeps isolated cannot be told, so every session without a pane is
    /// kept from clients until they read.
    Unknown,
}

impl Default for IsolatedBySeal {
    /// Nothing known to be isolated by a seal: what a run without a vault
    /// says.
    fn default() -> Self {
        Self::Known(BTreeSet::new())
    }
}

impl IsolatedBySeal {
    /// Whether a session without a pane may not be named to clients for
    /// it: it is isolated by its seal, or nothing can be told.
    pub fn keeps_from_clients(&self, session: &str) -> bool {
        match self {
            Self::Known(names) => names.contains(session),
            Self::Unknown => true,
        }
    }

    /// Whether a pane that shows this session is to be isolated: only for
    /// a seal that says so, never for what cannot be told.
    pub fn isolates(&self, session: &str) -> bool {
        matches!(self, Self::Known(names) if names.contains(session))
    }
}

/// [`Gate::isolated_by_seal`] from the seals and the store, for the window
/// at its start, before the gate is asked: without a vault nothing; with
/// the vault open from the index (giving a seal made before sessions kept
/// their content the content of its entry first,
/// [`Seals::keep_contents`]); while it is locked from what was read of the
/// index in this run, and [`IsolatedBySeal::Unknown`] if nothing was.
pub fn isolated_by_seal(seals: &Seals, store: &Store) -> IsolatedBySeal {
    match seals.reading() {
        Reading::Unsealed | Reading::Held(_) => IsolatedBySeal::default(),
        Reading::Open(_) => {
            let _ = seals.keep_contents(store, seal::SESSION_KIND);
            // So that a change of a profile can be named from now on.
            let _ = seals.keep_contents(store, seal::PROFILE_KIND);
            match seals.reading() {
                reading @ Reading::Open(_) => IsolatedBySeal::Known(
                    removed_sessions(store, &reading)
                        .into_iter()
                        .map(|gone| gone.name)
                        .collect(),
                ),
                _ => IsolatedBySeal::Unknown,
            }
        }
        // Without the index nothing tells whether an entry carries its
        // seal: every name the last read kept as isolated stays so.
        Reading::Withheld(_) => match seals.remembered_of(seal::SESSION_KIND) {
            Some(kept) => IsolatedBySeal::Known(
                kept.into_iter()
                    .filter(|(_, kept)| {
                        kept.get("isolated") == Some(&serde_json::Value::Bool(true))
                    })
                    .filter_map(|(_, kept)| Some(kept.get("session")?.as_str()?.to_owned()))
                    .collect(),
            ),
            None => IsolatedBySeal::Unknown,
        },
    }
}

/// The user's patterns that nobody sealed, and those whose seal stands
/// while their entry is gone or says something else: removed or changed
/// outside the window.
fn unconfirmed_patterns(store: &Store, opened: &seal::Opened) -> Vec<Unconfirmed> {
    let mut found = Vec::new();
    let live: Vec<(String, PatternValue)> = store
        .list::<PatternValue>(DANGER_KIND)
        .map(|listing| {
            listing
                .live()
                .filter_map(|entry| Some((entry.id.clone(), entry.value.clone()?)))
                .collect()
        })
        .unwrap_or_default();
    let sealed: Vec<String> = opened.sealed_ids(DANGER_KIND);
    for (id, value) in &live {
        let Ok(content) = serde_json::to_value(value) else {
            continue;
        };
        // One whose seal stands for other words is named below.
        if !opened.holds(DANGER_KIND, id, &content) && !sealed.contains(id) {
            found.push(Unconfirmed::of(
                SealedKind::Pattern,
                id.clone(),
                value.words.join(" "),
                &content,
            ));
        }
    }
    for (id, kept) in opened.kept(DANGER_KIND) {
        let standing = live.iter().find(|(known, _)| *known == id);
        let as_sealed = standing
            .and_then(|(_, value)| serde_json::to_value(value).ok())
            .is_some_and(|content| content == kept);
        if !as_sealed {
            let words = serde_json::from_value::<PatternValue>(kept.clone())
                .map(|value| value.words.join(" "))
                .unwrap_or_default();
            found.push(Unconfirmed::of(
                SealedKind::PatternRemoved,
                id,
                words,
                &kept,
            ));
        }
    }
    found
}

/// The levels of panes that nobody sealed, and those of a pane that is open
/// (`shown`: the sessions of the panes) whose seal stands while their entry
/// is gone or says something else. A seal left behind for a session no pane
/// shows holds nobody back and is not listed. None of the latter where the
/// register is in force: it says the level, whatever became of the entry.
fn unconfirmed_levels(
    store: &Store,
    reading: &Reading,
    opened: &seal::Opened,
    shown: &BTreeSet<SessionPlace>,
    register: Option<&crate::limits::Limits>,
) -> Vec<Unconfirmed> {
    let live: Vec<(String, serde_json::Value)> = store
        .list::<serde_json::Value>(PANE_LEVEL_KIND)
        .map(|listing| {
            listing
                .live()
                .filter_map(|entry| Some((entry.id.clone(), entry.value.clone()?)))
                .collect()
        })
        .unwrap_or_default();
    let sealed = opened.sealed_ids(PANE_LEVEL_KIND);
    let mut found = Vec::new();
    for (id, value) in &live {
        // One whose seal stands for something else is named below.
        if sealed.contains(id) {
            continue;
        }
        if let Some(level) = LevelValue::read(value) {
            found.push(
                Unconfirmed::of(SealedKind::PaneLevel, id.clone(), level.session, value)
                    .compared(reading, PANE_LEVEL_KIND),
            );
        }
    }
    for (id, kept) in opened.kept(PANE_LEVEL_KIND) {
        let Some(level) = LevelValue::read(&kept) else {
            continue;
        };
        let is_shown = shown.iter().any(|place| level.is_for(place));
        let now = live
            .iter()
            .find(|(known, _)| *known == id)
            .map(|(_, value)| value);
        if !is_shown || now == Some(&kept) {
            continue;
        }
        // With a register the seal of before says nothing. Its entry is a
        // proposal all the same, as long as the two agree: lifted is then
        // exactly what the page shows.
        let holds = register.is_none_or(|register| level.is_said_by(register));
        if !holds {
            continue;
        }
        // An entry that says no level is as good as gone.
        let now = now
            .filter(|value| LevelValue::read(value).is_some())
            .unwrap_or(&serde_json::Value::Null);
        found.push(
            Unconfirmed::of(SealedKind::PaneLevelRemoved, id, level.session, now)
                .compared(reading, PANE_LEVEL_KIND),
        );
    }
    found
}

/// The place of one wait. Dropping it, at the end of the wait or with the
/// future of a client that went, gives the place back.
struct WaitPlace<'a> {
    gate: &'a Gate,
    key: (&'static str, String),
}

impl Drop for WaitPlace<'_> {
    fn drop(&mut self) {
        let mut state = self.gate.state();
        let none_left = match state.waits.get_mut(&self.key) {
            Some(count) => {
                *count = count.saturating_sub(1);
                *count == 0
            }
            None => false,
        };
        if none_left {
            state.waits.remove(&self.key);
        }
        state.waits_all = state.waits_all.saturating_sub(1);
    }
}

/// What the gate found when it judged a call (step 4c).
struct Judged {
    /// What the question shows.
    check: Check,
    /// A simple command with no danger: a rule may cover it.
    may_rule: bool,
    /// A simple command whose only danger is reaching another machine, and
    /// that machine is the host of a profile clients may reach.
    only_remote: bool,
    /// All words of a simple command; empty otherwise.
    words: Vec<String>,
    /// A command that was read whole and holds nothing of the judge's hard
    /// list: a pane in auto mode lets it run unasked (`auto_mode`). Never for
    /// Enter, text or another key.
    auto_free: bool,
    /// The same, whether or not the pane is in auto mode now: for the words of
    /// the question alone ([`once`]). Nothing runs because of it.
    auto_would: bool,
    /// Why auto mode leaves it asked, in fixed words for the client.
    why: &'static str,
    /// Where the shell stood when it was judged, as the system said it.
    directory: Option<String>,
    /// The line at the cursor as the executor told it when the call was
    /// judged, whole, for a call that sends Enter or keys into it. Looked
    /// at again after the user's yes ([`Gate::still_as_asked`]).
    line: Option<String>,
}

impl Judged {
    /// What only warns: no permission or rule may cover it. `line` is the
    /// line at the cursor the question is about, if it is known.
    fn warning(dangers: Vec<Danger>, line: Option<String>) -> Self {
        let shown = line
            .as_deref()
            .map(shown_line)
            .filter(|shown| !shown.is_empty());
        Self {
            check: Check {
                dangers,
                shown,
                words: Vec::new(),
                sets: Vec::new(),
            },
            may_rule: false,
            only_remote: false,
            words: Vec::new(),
            auto_free: false,
            auto_would: false,
            why: "",
            directory: None,
            line,
        }
    }
}

/// What is known of an address before it is opened.
struct Opening {
    url: String,
    /// Its host in lower case, with the port if it has one.
    host: String,
    /// The user has to be asked.
    ask: bool,
    /// The id of the rule that lets it through, if one does.
    allowed_by: Option<String>,
}

/// Whether a tool hands an address to the browser.
fn opens_address(tool: &Tool) -> bool {
    matches!(tool, Tool::OpenReference { .. } | Tool::OpenLink { .. })
}

/// Whether an entry that is written only once in [`LIMITED_NOTED_MS`] is
/// due now; if so, now counts as the time of the last one.
fn is_due(last: &mut Option<u64>, now: u64) -> bool {
    // A time after now is from a clock that was set back since.
    let due = last.is_none_or(|last| last > now || now - last >= LIMITED_NOTED_MS);
    if due {
        *last = Some(now);
    }
    due
}

impl Record {
    /// By what the limits count a client: its role and its name. A client
    /// that connects anew is the same one; one that takes another name is
    /// held by the limits for all together.
    fn client_key(&self) -> (&'static str, String) {
        (self.client.role.name(), self.client.name.clone())
    }

    /// Whom a permission for a pane is given to.
    fn caller(&self) -> Caller {
        Caller {
            connection: self.connection,
            role: self.client.role.name(),
            name: self.client.name.clone(),
        }
    }

    fn of(connection: u64, client: &ClientInfo, tool: &Tool) -> Self {
        Self {
            connection,
            client: ClientInfo {
                role: client.role,
                name: clean_name(&client.name),
            },
            tool: tool.name(),
            level: tool.level().number(),
            pane: tool.pane(),
            profile: match tool {
                Tool::ConnectProfile { profile, .. }
                | Tool::ListHostSessions { profile }
                | Tool::OpenHostSession { profile, .. }
                | Tool::EndHostSession { profile, .. }
                | Tool::AddForward { profile, .. }
                | Tool::RemoveForward { profile, .. }
                | Tool::ListAgentSessions { profile }
                | Tool::ResumeAgentSession { profile, .. }
                    if is_profile_id(profile) =>
                {
                    Some(profile.clone())
                }
                _ => None,
            },
            key: match tool {
                Tool::SendKey { key, .. } => Some(key.name()),
                _ => None,
            },
            size: match tool {
                Tool::SetTextSize { size } if TEXT_SIZES.contains(size) => Some(*size),
                _ => None,
            },
            address: match tool {
                Tool::OpenLink { url } => Some(LoggedAddress::of(url)),
                _ => None,
            },
            // The ports of a forward, each only if it is one a forward may
            // have: a refused one is not taken into the log, so that the
            // entry of the refusal is written.
            local_port: match tool {
                Tool::AddForward { local_port, .. } | Tool::RemoveForward { local_port, .. }
                    if *local_port >= mimir_proto::FORWARD_LOWEST_LOCAL_PORT =>
                {
                    Some(*local_port)
                }
                _ => None,
            },
            remote_port: match tool {
                Tool::AddForward { remote_port, .. } if *remote_port > 0 => Some(*remote_port),
                _ => None,
            },
            allowed_by: None,
            approved_by: None,
            named: false,
            told: Mutex::new(None),
            answered: None,
        }
    }

    /// The user is asked about the call from now on.
    fn tell_asked(&self) {
        let told = self
            .told
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(told) = told {
            // Nobody listens any more: the client has gone.
            let _ = told.send(());
        }
    }
}

/// What a tool has to give back.
enum Expected {
    Done,
    /// The content of this pane.
    Content(u64),
    Opened,
    Profiles,
    /// The sessions of this profile.
    HostSessions(String),
    /// Which agent runs in this pane.
    Agent(u64),
    /// Who waits.
    Inbox,
    /// The folders.
    Folders,
    /// The id of a new folder.
    FolderCreated,
    /// The record of the agents of this pane.
    Record(u64),
    /// The port forwards.
    Forwards,
}

/// A refusal with one of the fixed sentences of this module.
fn fixed(code: RefusalCode, message: &'static str) -> Refusal {
    Refusal {
        code,
        message: message.to_owned(),
    }
}

fn refused(id: Option<u64>, refusal: Refusal) -> ServerMessage {
    ServerMessage::Refused {
        id,
        code: refusal.code,
        message: refusal.message,
        level: None,
    }
}

/// The sentence for a level that is switched off.
fn level_off(tool: &Tool, level: Level) -> &'static str {
    match level {
        Level::Read => "Level 1 (read) is switched off.",
        Level::Navigate => "Level 2 (navigate) is switched off.",
        Level::Write => "Level 3 (write) is switched off.",
        Level::Run if matches!(tool, Tool::WriteText { .. }) => {
            "A text with a line break, a tab or another control character needs level 4 (run), \
             which is switched off."
        }
        Level::Run => "Level 4 (run) is switched off.",
    }
}

/// What `Tool::ReadPane` is told when it asks for a number of lines out of
/// range. Says `MAX_READ_LINES`.
const BAD_LINES: &str = "The number of lines to read is a whole number from 1 to 2000.";

/// What `Tool::ReadPane` is told when it gives a marker for the last output.
const SINCE_FOR_LAST_OUTPUT: &str =
    "A marker (since) is for the screen and the scrollback, not for the last output.";

/// What `Tool::SetTextSize` is told when its number is no text size.
const NOT_A_TEXT_SIZE: &str = "A text size is one of 12, 14, 16, 18 and 20 (pixels).";

/// What a name is told that is longer than a name may be.
const LONG_NAME: &str = "A pane name has at most 64 characters, once control and invisible \
     characters are dropped.";

/// What a folder name is told that is longer than a name may be.
const LONG_FOLDER_NAME: &str = "A folder name has at most 64 characters, once control and \
     invisible characters are dropped.";

/// What a folder name is told that is empty once it is cleaned.
const EMPTY_FOLDER_NAME: &str = "A folder needs a name that is not empty.";

/// What a call is told that names a folder by anything but its id.
const NO_FOLDER_ID: &str =
    "A folder is named by its id, as list_folders gives it: 32 characters of 0-9 and a-f.";

/// What `Tool::ConnectProfile` is told when it names no id.
const NO_PROFILE_ID: &str =
    "A profile is named by its id, as list_profiles gives it: 32 characters of 0-9 and a-f.";

/// What a call about a session is told when the session cannot be one of
/// the profile it names.
const NO_SESSION_OF_PROFILE: &str = "A session is named by the id of its profile and by its own \
     name, as list_host_sessions gives it for that profile.";

/// What a call about a session on this machine is told when the name is
/// none of Mimir's sessions there.
const NO_LOCAL_SESSION: &str = "A session on this machine is named by its own name, as \
     list_host_sessions gives it for the profile local.";

/// Whether a session of this name can be one of the profile named, or of
/// this machine where [`THIS_MACHINE`] stands in the place of a profile:
/// the one rule for the questions and for the answers of the window.
fn session_of(profile: &str, session: &str) -> bool {
    if profile == THIS_MACHINE {
        mimir_proto::pane_session_number(session).is_some()
    } else {
        host_sessions::belongs(profile, session)
    }
}

/// The longest name of a host `Tool::FoldGroup` takes, in bytes.
const MAX_GROUP_HOST: usize = 255;

/// Whether this can be the name of a host as `Tool::ListPanes` gives it:
/// one plain line, not empty, not too long.
fn host_fits(host: &str) -> bool {
    !host.trim().is_empty() && host.len() <= MAX_GROUP_HOST && is_plain(host)
}

/// What `Tool::FoldGroup` is told when it names no group or more than one.
const ONE_GROUP: &str =
    "A group is named by exactly one of folder (its id), host (as list_panes gives it) and \
     pane (the Git directory that pane stands in).";

/// What `Tool::FoldGroup` is told when its host is no plain name.
const BAD_GROUP_HOST: &str =
    "A host is named as list_panes gives it: one line of at most 255 bytes.";

/// What `Tool::ResizeSplit` is told when the border would not move or move
/// too far. Says `MAX_RESIZE_PERCENT`.
const BAD_PERCENT: &str = "A border moves by a percent from -90 to 90 of the room of its \
     split, not 0; positive is right or down.";

/// What `Tool::SetWidth` is told when the width is none. Says
/// `MAX_PART_WIDTH`.
const BAD_WIDTH: &str = "A width is a number of pixels from 1 to 4000; the window holds it to \
     its own limits.";

/// What `Tool::MovePane` is told when a pane is to go beside itself.
const BESIDE_ITSELF: &str = "A pane is moved beside another pane, not beside itself.";

/// What `Tool::AddForward` and `Tool::RemoveForward` are told when a port
/// here is no port a forward may listen on.
const BAD_LOCAL_PORT: &str =
    "The port on this machine is one from 1024 to 65535: below 1024 only root may listen.";

/// What `Tool::AddForward` is told when the port on the host is 0.
const BAD_REMOTE_PORT: &str = "The port on the host is one from 1 to 65535.";

/// What `Tool::AddForward` is told when its host is not a plain name.
const BAD_FORWARD_HOST: &str = "The host a forward leads to is a name or an IPv4 address of \
     letters, digits, - and dots, at most 253 characters; left out, it is localhost of the host.";

/// A forward as the call asks for it, with the host it leads to filled in.
pub fn forward_of(
    profile: &str,
    local_port: u16,
    remote_host: Option<&str>,
    remote_port: u16,
) -> PortForward {
    PortForward {
        profile: profile.to_owned(),
        local_port,
        remote_host: remote_host.unwrap_or(FORWARD_DEFAULT_HOST).to_owned(),
        remote_port,
    }
}

/// Whether a forward the window lists is in the form a client may get.
fn forward_fits(forward: &PortForward) -> bool {
    is_profile_id(&forward.profile) && forward_problem(forward).is_none()
}

/// Step 4: what is wrong with a call in itself.
fn valid(tool: &Tool) -> Result<(), Refusal> {
    let wrong = match tool {
        Tool::AddForward { profile, .. } | Tool::RemoveForward { profile, .. }
            if !is_profile_id(profile) =>
        {
            NO_PROFILE_ID
        }
        Tool::AddForward {
            profile,
            local_port,
            remote_host,
            remote_port,
        } => match forward_problem(&forward_of(
            profile,
            *local_port,
            remote_host.as_deref(),
            *remote_port,
        )) {
            Some(mimir_proto::ForwardProblem::LocalPort) => BAD_LOCAL_PORT,
            Some(mimir_proto::ForwardProblem::RemotePort) => BAD_REMOTE_PORT,
            Some(_) => BAD_FORWARD_HOST,
            None => return Ok(()),
        },
        Tool::RemoveForward { local_port, .. }
            if *local_port < mimir_proto::FORWARD_LOWEST_LOCAL_PORT =>
        {
            BAD_LOCAL_PORT
        }
        Tool::HeldCall { .. } if !held::is_whole(tool) => held::HALF,
        Tool::WriteText { text, .. } if text.is_empty() => EMPTY_TEXT,
        Tool::WriteText { text, .. } if text.len() > MAX_TEXT => LONG_TEXT,
        Tool::RunCommand { command, .. } if command.trim().is_empty() => EMPTY_COMMAND,
        Tool::RunCommand { command, .. } if command.len() > command::MAX_COMMAND => LONG_COMMAND,
        Tool::RunCommand { command, .. }
            if command
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r')) =>
        {
            KEYS_IN_COMMAND
        }
        Tool::OpenPane {
            beside: None,
            side: Some(_),
            ..
        } => SIDE_WITHOUT_PANE,
        Tool::OpenReference { number, .. }
            if !(1..=forge::MAX_REFERENCE_NUMBER).contains(number) =>
        {
            BAD_NUMBER
        }
        // The one rule for what may be opened, the same as for links in a
        // pane and in the agent panel.
        Tool::OpenLink { url } if !is_web_link(url) => NOT_A_LINK,
        Tool::ConnectProfile { profile, .. } if !is_profile_id(profile) => NO_PROFILE_ID,
        // The sessions of this machine are asked for by its word, those of
        // a host by the id of its profile.
        Tool::ListHostSessions { profile }
            if profile != THIS_MACHINE && !is_profile_id(profile) =>
        {
            NO_PROFILE_ID
        }
        Tool::OpenHostSession {
            profile, session, ..
        }
        | Tool::EndHostSession { profile, session }
            if profile == THIS_MACHINE && !session_of(profile, session) =>
        {
            NO_LOCAL_SESSION
        }
        Tool::OpenHostSession {
            profile, session, ..
        }
        | Tool::EndHostSession { profile, session }
            if !session_of(profile, session) =>
        {
            NO_SESSION_OF_PROFILE
        }
        Tool::FoldGroup {
            folder, host, pane, ..
        } => match (folder, host, pane) {
            (Some(folder), None, None) if is_profile_id(folder) => return Ok(()),
            (Some(_), None, None) => NO_FOLDER_ID,
            (None, Some(host), None) if host_fits(host) => return Ok(()),
            (None, Some(_), None) => BAD_GROUP_HOST,
            (None, None, Some(_)) => return Ok(()),
            _ => ONE_GROUP,
        },
        Tool::ResizeSplit { percent, .. }
            if *percent == 0 || !(-MAX_RESIZE_PERCENT..=MAX_RESIZE_PERCENT).contains(percent) =>
        {
            BAD_PERCENT
        }
        Tool::SetWidth { width, .. } if !(1..=MAX_PART_WIDTH).contains(width) => BAD_WIDTH,
        Tool::MovePane { pane, beside, .. } if pane == beside => BESIDE_ITSELF,
        Tool::SetTextSize { size } if !TEXT_SIZES.contains(size) => NOT_A_TEXT_SIZE,
        Tool::ReadPane {
            lines: Some(lines), ..
        } if !(1..=MAX_READ_LINES).contains(lines) => BAD_LINES,
        // The output of the last command has no lasting row numbers.
        Tool::ReadPane {
            what: ReadWhat::LastOutput,
            since: Some(_),
            ..
        } => SINCE_FOR_LAST_OUTPUT,
        Tool::WaitFor { timeout_ms, .. } if !(1..=MAX_WAIT_MS).contains(timeout_ms) => BAD_WAIT,
        Tool::ReadRecord {
            limit: Some(limit), ..
        } if !(1..=MAX_RECORD_ENTRIES).contains(limit) => BAD_RECORD_LIMIT,
        // The one rule for a name, the same as for a name the user types,
        // also for a pane opened on a host under a name.
        Tool::NamePane { name, .. }
        | Tool::OpenPane {
            name: Some(name), ..
        }
        | Tool::ConnectProfile {
            name: Some(name), ..
        }
        | Tool::OpenHostSession {
            name: Some(name), ..
        } if pane_name::cleaned(name).is_err() => LONG_NAME,
        // A folder's name follows the one rule for names, and is not empty:
        // a folder without a name could not be told from another.
        Tool::CreateFolder { name } | Tool::RenameFolder { name, .. } => {
            match pane_name::cleaned(name) {
                Err(_) => LONG_FOLDER_NAME,
                Ok(None) => EMPTY_FOLDER_NAME,
                Ok(Some(_)) => return folder_named(tool),
            }
        }
        Tool::MoveToFolder { .. } | Tool::RemoveFolder { .. } | Tool::MoveFolder { .. } => {
            return folder_named(tool)
        }
        _ => return Ok(()),
    };
    Err(fixed(RefusalCode::Invalid, wrong))
}

/// Whether the folder a call names, if it names one, is named by an id of
/// the store's form.
fn folder_named(tool: &Tool) -> Result<(), Refusal> {
    let folder = match tool {
        Tool::MoveToFolder { folder, .. } => folder.as_deref(),
        Tool::RemoveFolder { folder }
        | Tool::RenameFolder { folder, .. }
        | Tool::MoveFolder { folder, .. } => Some(folder.as_str()),
        _ => None,
    };
    match folder {
        Some(folder) if !is_profile_id(folder) => Err(fixed(RefusalCode::Invalid, NO_FOLDER_ID)),
        _ => Ok(()),
    }
}

/// Whether a folder the window tells of is in the form a client may get:
/// an id of the store's form and a name as the field for names leaves it.
fn folder_fits(info: &FolderInfo) -> bool {
    is_profile_id(&info.folder) && pane_name::cleaned(&info.name) == Ok(Some(info.name.clone()))
}

/// Whether what the executor says of an agent is what a client may get:
/// where nothing is known, no agent is named, and a directory is one line
/// of no more than `MAX_AGENT_DIRECTORY` bytes without a character that
/// must not reach a client as part of data. Cutting and cleaning is the
/// work of whoever makes the answer; this is a second look with the same
/// list of characters.
fn agent_fits(known: bool, agent: Option<&AgentInfo>) -> bool {
    let Some(agent) = agent else {
        return true;
    };
    let directory_fits = agent
        .directory
        .as_deref()
        .is_none_or(|directory| directory.len() <= MAX_AGENT_DIRECTORY && is_plain(directory));
    known && directory_fits
}

/// Whether a line from a host is free of what a client must not get as
/// part of it: line breaks and other control characters, and characters
/// that turn the direction of writing or take no room.
fn is_plain(line: &str) -> bool {
    !line.chars().any(is_hidden)
}

/// A refusal of the executor as a client gets it. The code stays. The
/// message becomes one plain line, and for a pane that is not there it
/// becomes the sentence an isolated pane gets, so that the two cannot be
/// told apart. `RefusalCode::Isolated` is not passed on either.
fn from_executor(refusal: Refusal) -> Refusal {
    match refusal.code {
        RefusalCode::UnknownPane | RefusalCode::Isolated => {
            fixed(RefusalCode::UnknownPane, UNKNOWN_PANE)
        }
        // Always the same sentence: nothing of the core's words about the
        // vault reaches a client.
        RefusalCode::Locked => fixed(RefusalCode::Locked, VAULT_LOCKED),
        code => {
            let message = one_line(&refusal.message, MAX_MESSAGE);
            if message.is_empty() {
                fixed(code, NO_REASON)
            } else {
                Refusal { code, message }
            }
        }
    }
}

/// The name a client gives itself is data: its first line, cleaned and cut,
/// without quotes, so that it cannot close the ones the window puts around
/// it. A name of Mimir's own is not the client's to take.
fn clean_name(name: &str) -> String {
    let kept: String = one_line(name, MAX_NAME)
        .chars()
        .filter(|character| !is_quote(*character))
        .collect();
    let name = kept.trim();
    if name.is_empty() || is_own_name(name) {
        UNNAMED.to_owned()
    } else {
        name.to_owned()
    }
}

/// Quotation marks of any kind, and what looks like one.
fn is_quote(character: char) -> bool {
    matches!(
        character,
        '"' | '\'' | '`' | '\u{B4}' | '\u{AB}' | '\u{BB}'
            // Curly, low and angled ones, and primes.
            | '\u{2018}'..='\u{201F}'
            | '\u{2032}'..='\u{2037}'
            | '\u{2039}'
            | '\u{203A}'
            // Ornaments, the brackets of Chinese and Japanese, wide forms.
            | '\u{275B}'..='\u{275E}'
            | '\u{300C}'..='\u{300F}'
            | '\u{301D}'..='\u{301F}'
            | '\u{FF02}'
            | '\u{FF07}'
    )
}

/// Whether a name reads as one of Mimir's own: whatever begins with the
/// name of the program, and the words the audit log uses for the window, the
/// user, the hooks and the logins. Case and everything but letters and
/// digits is passed over. Letters of another script that only look alike are
/// not found; the window says of every name that the client chose it.
fn is_own_name(name: &str) -> bool {
    let plain: String = name
        .chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    plain.starts_with("mimir")
        || [
            WINDOW,
            USER_ROLE,
            crate::audit::HOOK,
            crate::audit::LOGIN,
            crate::audit::CORE,
        ]
        .contains(&plain.as_str())
}

/// The first line of `text` without control characters, without characters
/// that turn the direction of writing or take no room, without spaces
/// around it, cut to `limit` characters. Never reads further than it keeps.
fn one_line(text: &str, limit: usize) -> String {
    let line: String = text
        .chars()
        .take_while(|character| !breaks_line(*character))
        .filter(|character| !is_hidden(*character))
        .skip_while(|character| character.is_whitespace())
        .take(limit)
        .collect();
    line.trim_end().to_owned()
}

/// How many characters of the end of a line too long to show are kept.
const SHOWN_END: usize = 4 << 10;

/// The line at the cursor as a question shows it: one line, and what does
/// not show written as its code, whole up to [`MAX_SHOWN_LINE`] characters.
/// Blanks stay as they are: the window writes a run of them as a counted
/// mark and one that is no plain blank as its code (findings P2 and P15 of
/// the fifth review); packed into one here, neither could be seen. A line
/// longer than that is shown by its beginning and its end with a mark
/// between that says how much is left out: what stands at the end runs too.
/// One the terminal did not read whole says that first.
fn shown_line(line: &str) -> String {
    let (line, cut) = standing_line::uncut(line);
    let mut written = String::with_capacity(line.len());
    if cut {
        written.push_str(standing_line::NOT_READ);
        written.push(' ');
    }
    for character in line.trim().chars() {
        if is_hidden(character) {
            written.extend(character.escape_unicode());
        } else {
            written.push(character);
        }
    }
    let count = written.chars().count();
    if count <= MAX_SHOWN_LINE {
        return written;
    }
    let mark_room = 32;
    let head = MAX_SHOWN_LINE - SHOWN_END - mark_room;
    let left_out = count - head - SHOWN_END;
    let beginning: String = written.chars().take(head).collect();
    let end: String = written.chars().skip(count - SHOWN_END).collect();
    format!("{beginning} [… {left_out} more …] {end}")
}

/// A line break in any of its forms.
fn breaks_line(character: char) -> bool {
    matches!(
        character,
        '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

/// Milliseconds since the Unix epoch; zero if the clock of the system
/// stands before it.
fn system_clock() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
mod vault_locked {
    use super::*;

    /// A read of the record while the vault is locked reaches a client as
    /// one fixed sentence, whatever the executor said.
    #[test]
    fn a_locked_vault_is_one_fixed_refusal() {
        let told = from_executor(Refusal {
            code: RefusalCode::Locked,
            message: "/home/dev/.local/share/mimir-rs-record: locked".to_owned(),
        });
        assert_eq!(told, fixed(RefusalCode::Locked, VAULT_LOCKED));
    }
}
