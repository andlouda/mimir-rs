//! `mimir install-files`: what `ci/install-local.sh` has the program do,
//! because a shell cannot do it without a gap between looking at a path and
//! using it ([`mimir_core::installer`]). This module reads the words of the
//! script and says in the language of the user what the core found; it
//! decides nothing.
//!
//! It is no function of the running Mimir: the user installs by hand,
//! outside of it, and there is no tool for it (`docs/SPEC.md`, "Installation
//! je Nutzer").

use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use mimir_core::installed::Layout;
use mimir_core::installer::{self, Code, Comparison, Data, Message, Order, Quiet, Told, Version};
use mimir_core::instance::Instance;
use rust_i18n::t;

/// The number of the words below. The script asks for it first: a program
/// from before this module does not know the word and says so.
pub const FORM: u32 = 2;

/// What the script asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    /// Say [`FORM`].
    Form,
    Install(Box<Order>),
    Verify,
    RollBack {
        force: bool,
    },
    /// Take back a change that was cut off.
    Tidy,
    Uninstall {
        force: bool,
        with_data: bool,
    },
}

/// A file to install, and its checksum if the script knows it.
type Source = (PathBuf, Option<String>);

/// Reads the words after `install-files`. The error is the word that is
/// wrong.
///
/// ```text
/// form | verify | tidy | rollback [--force] | uninstall [--force] [--with-data]
/// install [--force] --commit C --mimir FILE SHA256 --hook FILE SHA256
///         --entry FILE --icon FILE --about FILE
///         --license FILE --notice FILE --third-party FILE SHA256
/// ```
pub fn parse(words: impl IntoIterator<Item = String>) -> Result<Task, String> {
    let mut words = words.into_iter();
    let verb = words.next().unwrap_or_default();
    let (mut force, mut with_data) = (false, false);
    let mut commit = None;
    let mut sources: [Option<Source>; 8] = Default::default();
    while let Some(word) = words.next() {
        let mut value = || words.next().ok_or_else(|| word.clone());
        match (verb.as_str(), word.as_str()) {
            ("install" | "rollback" | "uninstall", "--force") => force = true,
            ("uninstall", "--with-data") => with_data = true,
            ("install", "--commit") => commit = Some(value()?),
            ("install", "--mimir") => sources[0] = Some((value()?.into(), Some(value()?))),
            ("install", "--hook") => sources[1] = Some((value()?.into(), Some(value()?))),
            ("install", "--entry") => sources[2] = Some((value()?.into(), None)),
            ("install", "--icon") => sources[3] = Some((value()?.into(), None)),
            ("install", "--about") => sources[4] = Some((value()?.into(), None)),
            ("install", "--license") => sources[5] = Some((value()?.into(), None)),
            ("install", "--notice") => sources[6] = Some((value()?.into(), None)),
            ("install", "--third-party") => {
                sources[7] = Some((value()?.into(), Some(value()?)));
            }
            _ => return Err(word),
        }
    }
    match verb.as_str() {
        "form" => Ok(Task::Form),
        "verify" => Ok(Task::Verify),
        "tidy" => Ok(Task::Tidy),
        "rollback" => Ok(Task::RollBack { force }),
        "uninstall" => Ok(Task::Uninstall { force, with_data }),
        "install" => {
            let all: Option<Vec<Source>> = sources.into_iter().collect();
            let Some(sources) = all.and_then(|all| <[Source; 8]>::try_from(all).ok()) else {
                return Err(verb);
            };
            Ok(Task::Install(Box::new(Order {
                commit: commit.ok_or_else(|| verb.clone())?,
                at: now(),
                sources,
                force,
            })))
        }
        _ => Err(format!("install-files {verb}")),
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The key of the text of a code.
pub fn text_key(code: Code) -> String {
    format!("install.{}", code.word())
}

/// What a message says, in the language of the run.
pub fn sentence(message: &Message) -> String {
    let key = text_key(message.code);
    let key = key.as_str();
    t!(
        key,
        what = message.what,
        quoted = message.quoted(),
        found = message.found,
        expected = message.expected,
        number = message.number
    )
    .into_owned()
}

/// Says a line. A reader that is gone does not stop the work.
fn say(line: &str) {
    let _ = writeln!(std::io::stdout(), "{line}");
}

fn warn(message: &Message) {
    let text = t!("install.warning", text = sentence(message));
    let _ = writeln!(std::io::stderr(), "{text}");
}

fn refuse(message: &Message) -> bool {
    let text = t!("install.refused", text = sentence(message));
    let _ = writeln!(std::io::stderr(), "{text}");
    false
}

/// Does what the script asks for. `false` if it was refused, failed, or
/// found a difference.
pub fn run(task: &Task, variable: impl Fn(&str) -> Option<String>) -> bool {
    if *task == Task::Form {
        say(&FORM.to_string());
        return true;
    }
    let layout = match installer::layout(&variable) {
        Ok(layout) => layout,
        Err(problem) => return refuse(&problem),
    };
    match task {
        Task::Form => true,
        Task::Install(order) => told(installer::install(&layout, order), say_installed),
        Task::Verify => match installer::verify(&layout).result {
            Ok(found) => say_compared(&found),
            Err(problem) => refuse(&problem),
        },
        Task::RollBack { force } => told(installer::roll_back(&layout, now(), *force), |now| {
            let before = now.before.as_deref().unwrap_or_default();
            say(&t!(
                "install.rolled_back",
                before = before,
                commit = now.commit
            ));
            say_files(now);
            say(&t!("install.still_runs"));
        }),
        Task::Tidy => told(installer::tidy(&layout), |_| {}),
        Task::Uninstall { force, with_data } => uninstall(&layout, *force, *with_data, &variable),
    }
}

/// Says the notes of a run, then what it did or why it did not.
fn told<T>(run: Told<T>, done: impl FnOnce(&T)) -> bool {
    run.notes.iter().for_each(warn);
    match run.result {
        Ok(result) => {
            done(&result);
            true
        }
        Err(problem) => refuse(&problem),
    }
}

fn say_files(version: &Version) {
    say(&t!("install.commit", commit = version.commit));
    for (path, sum) in &version.files {
        say(&format!("  {sum}  {}", path.display()));
    }
}

fn say_installed(now: &Version) {
    if now.already {
        say(&t!("install.already"));
    } else {
        say(&t!("install.done"));
    }
    say_files(now);
    if !now.already && now.before.is_some() {
        say(&t!("install.still_runs"));
    }
}

fn say_compared(found: &Comparison) -> bool {
    say(&t!("install.installed_commit", commit = found.commit));
    for line in &found.lines {
        if line.code == Code::Fits {
            say(&sentence(line));
        } else {
            say(&t!("install.differs", text = sentence(line)));
        }
    }
    match &found.previous {
        Some(commit) => say(&t!("install.previous_commit", commit = commit)),
        None => say(&t!("install.previous_none")),
    }
    if found.fits() {
        say(&t!("install.all_fits"));
    } else {
        say(&t!("install.some_differ"));
    }
    found.fits()
}

fn uninstall(
    layout: &Layout,
    force: bool,
    with_data: bool,
    variable: &impl Fn(&str) -> Option<String>,
) -> bool {
    // Said before anything goes, and before the question about the data:
    // some of it is removed with Mimir, on its page Hooks, and cannot be
    // once the program or its profiles are gone.
    say_what_stays(layout);
    let data = if with_data {
        match ask_for_data(layout, variable) {
            Ok(data) => data,
            Err(()) => return false,
        }
    } else {
        None
    };
    let removed = installer::uninstall(layout, force);
    let nothing = matches!(&removed.result, Err(problem) if problem.code == Code::NothingInstalled);
    if nothing {
        removed.notes.iter().for_each(warn);
        say(&t!("install.was_not_installed"));
    } else {
        let done = told(removed, |lines| {
            for line in lines {
                if line.code == Code::ChangedStays {
                    warn(line);
                } else {
                    say(&sentence(line));
                }
            }
        });
        if !done {
            return false;
        }
    }
    match data {
        Some((data, quiet)) => {
            let (directories, result) = data.remove(&quiet);
            for directory in directories {
                say(&t!("install.data_removed", path = directory.display()));
            }
            if let Err(problem) = result {
                return refuse(&problem);
            }
        }
        None if with_data => {}
        None => say(&t!("install.data_stays")),
    }
    true
}

/// What no uninstall removes, each with how to remove it (finding SF-4 of
/// the audit of 25 December 2026: none of it was named anywhere). The same
/// list stands in `docs/INSTALL.md`, "Was bleibt".
fn say_what_stays(layout: &Layout) {
    let mimir = Instance::PRODUCTION;
    let claude = layout.home.join(".claude").join("settings.json");
    say(&t!("install.stays_title"));
    say(&t!("install.stays_tmux", server = mimir.tmux_server()));
    say(&t!(
        "install.stays_claude",
        file = claude.display(),
        suffix = mimir_core::claude_hooks::BACKUP_SUFFIX
    ));
    say(&t!(
        "install.stays_hosts",
        directory = mimir.host_directory(),
        uploads = mimir.host_upload_directory(),
        server = mimir.tmux_server(),
        suffix = mimir_core::claude_hooks::BACKUP_SUFFIX
    ));
    say(&t!(
        "install.stays_keyring",
        application = mimir.keyring_application()
    ));
    say(&t!("install.stays_runtime", directory = mimir.directory()));
    say(&t!("install.stays_instances"));
}

/// Asks at the terminal for the one word that removes Mimir's data. `None`
/// if there is none; an error if nothing may be removed, which is said.
fn ask_for_data(
    layout: &Layout,
    variable: &impl Fn(&str) -> Option<String>,
) -> Result<Option<(Data, Quiet)>, ()> {
    let refused = |problem: Message| {
        refuse(&problem);
        say(&t!("install.nothing_removed"));
    };
    let mut input = std::io::stdin().lock();
    if !input.is_terminal() || !std::io::stdout().is_terminal() {
        say(&t!("install.data_no_terminal"));
        say(&t!("install.nothing_removed"));
        return Err(());
    }
    let data = Data::find(layout, variable).map_err(refused)?;
    if data.directories.is_empty() {
        say(&t!("install.data_none"));
        return Ok(None);
    }
    // From here on no Mimir can start as the one that keeps the window.
    let quiet = data.quiet().map_err(refused)?;
    say(&t!("install.data_question"));
    for directory in &data.directories {
        say(&format!("  {}", directory.display()));
    }
    say(&t!("install.data_lost"));
    say(&t!(
        "install.data_keyring",
        application = Instance::PRODUCTION.keyring_application()
    ));
    let word = t!("install.data_word");
    let _ = write!(
        std::io::stdout(),
        "{} ",
        t!("install.data_type", word = word)
    );
    let _ = std::io::stdout().flush();
    let mut typed = String::new();
    let read = input.read_line(&mut typed);
    if read.is_err() || typed.trim_end_matches(['\r', '\n']) != word {
        say(&t!("install.data_not_confirmed"));
        say(&t!("install.nothing_removed"));
        return Err(());
    }
    Ok(Some((data, quiet)))
}
