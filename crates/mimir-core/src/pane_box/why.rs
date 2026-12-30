//! Why this machine makes no box: read from the step at which a box that was
//! tried failed, and from what the system says of its own settings.

use std::path::Path;

use mimir_box::{Refused, Step};
use mimir_proto::WhyNoBox;
use rustix::io::Errno;

/// The line a box that was tried says about its failure: the step, the
/// number of the error (0 where the system gave none) and, where the failure
/// has one, the place, which may hold blanks and stands last for that. A line
/// break in a name would end the line: it is written as a blank.
pub(super) fn said(refused: &Refused) -> String {
    let error = refused.error.raw_os_error().unwrap_or(0);
    let mut line = format!("{} {error}", refused.step.word());
    if let Some(path) = &refused.path {
        line.push(' ');
        let name = path.to_string_lossy();
        line.extend(
            name.chars()
                .map(|sign| if sign.is_control() { ' ' } else { sign }),
        );
    }
    line
}

/// What of such a line is kept for the user where the reason is no other
/// than [`WhyNoBox::Unknown`]: the line itself, where it begins with a step.
/// The window makes its sentence from it (`mimir_ui::runtime_view`).
pub(super) fn kept(line: &str) -> Option<String> {
    let line = line.trim();
    let step = line.split_whitespace().next().and_then(Step::of_word)?;
    // Only what `said` writes: it begins with a step.
    line.starts_with(step.word()).then(|| line.to_owned())
}

/// What the system says of namespaces for ordinary users. `None` where it
/// does not say: a kernel without that setting has no such bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Facts {
    /// Whether one of the kinds of namespaces is limited to none.
    pub(super) none_allowed: bool,
    /// Whether Debian's own switch forbids them.
    pub(super) switched_off: bool,
    /// Whether AppArmor takes the rights in them away.
    pub(super) restricted: bool,
}

impl Facts {
    /// Of these files, by their names below `/proc/sys`.
    pub(super) fn read(file: impl Fn(&str) -> Option<String>) -> Self {
        let number = |name: &str| file(name)?.trim().parse::<u64>().ok();
        let kinds = ["user", "pid", "mnt", "ipc"];
        Self {
            none_allowed: kinds
                .iter()
                .any(|kind| number(&format!("user/max_{kind}_namespaces")) == Some(0)),
            switched_off: number("kernel/unprivileged_userns_clone") == Some(0),
            restricted: number("kernel/apparmor_restrict_unprivileged_userns")
                .is_some_and(|value| value != 0),
        }
    }

    pub(super) fn of_this_machine() -> Self {
        let settings = Path::new("/proc/sys");
        Self::read(|name| std::fs::read_to_string(settings.join(name)).ok())
    }
}

/// The reason, from what a box that was tried said ([`said`]).
pub(super) fn why(line: &str, facts: &Facts) -> WhyNoBox {
    if facts.none_allowed || facts.switched_off {
        return WhyNoBox::NamespacesOff;
    }
    let mut words = line.split_whitespace();
    let step = words.next().and_then(Step::of_word);
    let error = words.next().and_then(|word| word.parse::<i32>().ok());
    let is = |errors: &[Errno]| errors.iter().any(|one| Some(one.raw_os_error()) == error);
    let forbidden = is(&[Errno::PERM, Errno::ACCESS]);
    match step {
        Some(Step::Root) => WhyNoBox::Root,
        // A kernel without them. That none are left (`ENOSPC`) is another
        // matter: a program of the user can use them up, and the settings
        // above say where there are none for anybody.
        Some(Step::Namespaces) if is(&[Errno::NOSYS, Errno::INVAL]) => WhyNoBox::NamespacesOff,
        // AppArmor lets the namespace be made and takes the rights in it
        // away: then the first step that needs one fails. Not a place that
        // could not be hidden: a directory the user shut says the same.
        Some(Step::Numbers | Step::Mounts | Step::Proc) if forbidden && facts.restricted => {
            WhyNoBox::Policy
        }
        Some(Step::Namespaces) if forbidden => WhyNoBox::Policy,
        // The kernel gives a new `/proc` only to whoever sees all of the one
        // that is there; in a container parts of it are covered.
        Some(Step::Proc) if forbidden => WhyNoBox::NoProc,
        _ => WhyNoBox::Unknown,
    }
}
