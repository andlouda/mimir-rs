//! What `mimir box` says in the pane when the box was not made
//! (`docs/SPEC.md`, "Laufzeit eines Panes"): one plain sentence, in the
//! language of the user.

use mimir_core::pane_box::{BoxStep, Ended, Refused, NOT_MADE};
use rust_i18n::t;

/// The exit code of a run as `mimir box`. Says before why, where the program
/// was not started.
pub fn code(ended: &Ended) -> u8 {
    let (code, said) = match ended {
        Ended::Code(code) => return *code,
        Ended::Usage => (NOT_MADE, Said::Usage),
        Ended::Refused(refused) => (refused.code(), Said::Refused(refused)),
    };
    // The language is only looked up for a sentence that is said.
    rust_i18n::set_locale(crate::locale_from(|name| std::env::var(name).ok()));
    eprintln!("mimir: {}", said.sentence());
    code
}

/// Says in the pane, before its program starts, that Mimir will not believe
/// what comes out of this box, and what helps
/// (`mimir_core::pane_box::is_unknown_to_mimir`).
pub fn say_that_nobody_is_heard() {
    rust_i18n::set_locale(crate::locale_from(|name| std::env::var(name).ok()));
    eprintln!("mimir: {}", t!("cli.box_not_heard"));
}

enum Said<'a> {
    Usage,
    Refused(&'a Refused),
}

impl Said<'_> {
    fn sentence(&self) -> String {
        match self {
            Self::Usage => t!("cli.box_usage").into_owned(),
            Self::Refused(refused) => sentence(refused),
        }
    }
}

/// Why there is no box, or no program in it.
pub fn sentence(refused: &Refused) -> String {
    let reason = refused.error.to_string();
    // Any program can give a socket or a directory its name: what steers a
    // terminal is not handed on to the one of the pane.
    let place = refused.path.as_ref().map_or_else(
        || "?".to_owned(),
        |path| path.to_string_lossy().replace(char::is_control, " "),
    );
    let why = match (refused.step, &refused.path) {
        (BoxStep::Program, _) => {
            return t!("cli.box_no_program", reason = reason).into_owned();
        }
        // This one was made, and has ended since.
        (BoxStep::Unguarded, _) => {
            return t!("cli.box_unguarded", reason = reason).into_owned();
        }
        (BoxStep::Root, _) => t!("cli.box_root"),
        (BoxStep::Snapshot, _) => t!("cli.box_snapshot", path = place),
        (BoxStep::Search, _) => t!("cli.box_search", path = place),
        (BoxStep::Guard, _) => t!("cli.box_guard"),
        (BoxStep::Outside, _) => t!("cli.box_no_terminal_outside"),
        (BoxStep::Namespaces | BoxStep::Numbers, _) => t!("cli.box_no_namespaces"),
        (BoxStep::Hide, Some(_)) => t!("cli.box_not_hidden", path = place),
        (BoxStep::Mounts | BoxStep::Hide, _) => t!("cli.box_no_mounts"),
        (BoxStep::Terminal, _) => t!("cli.box_no_terminal"),
        (BoxStep::Proc, _) => t!("cli.box_no_proc"),
        (BoxStep::Start, _) => t!("cli.box_no_first"),
    };
    // The step as well: a box that fails after the one that was tried did not
    // is told of here alone (finding L6).
    let step = refused.step.word();
    t!("cli.box_not_made", why = why, step = step, reason = reason).into_owned()
}
