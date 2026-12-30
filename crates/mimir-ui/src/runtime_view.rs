//! What the window says about what panes run in (`docs/SPEC.md`, "Laufzeit
//! eines Panes"): what is set, why this machine makes no box if it makes
//! none, every pane that has none with the reason, and what a box does not
//! hold. Words only; the pages draw them.

use std::path::PathBuf;

use mimir_proto::{PaneRunsIn, PaneRuntime, PlainWhy, WhyNoBox};
use rust_i18n::t;

/// What the core said last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeState {
    /// What panes are opened in from now on.
    pub set: PaneRuntime,
    /// Why this machine makes no box.
    pub no_box: Option<WhyNoBox>,
    /// The link that reason speaks of, where it speaks of one.
    pub link: Option<String>,
    pub panes: Vec<PaneRunsIn>,
}

/// Why no box is made, as the end of a sentence. `link` is the one
/// [`WhyNoBox::LinkOnTheWay`] speaks of.
pub fn reason(why: WhyNoBox, link: Option<&str>) -> String {
    match why {
        WhyNoBox::NamespacesOff => t!("runtime.why_namespaces_off"),
        WhyNoBox::Policy => t!("runtime.why_policy"),
        WhyNoBox::NoProc => t!("runtime.why_no_proc"),
        WhyNoBox::Host => t!("runtime.why_host"),
        WhyNoBox::Root => t!("runtime.why_root"),
        WhyNoBox::NoProgram => t!("runtime.why_no_program"),
        WhyNoBox::ProgramReplaced => t!("runtime.why_program_replaced"),
        WhyNoBox::LinkOnTheWay => {
            t!("runtime.why_link_on_the_way", link = link.unwrap_or("?"))
        }
        WhyNoBox::TooSlow => t!("runtime.why_too_slow"),
        WhyNoBox::Unknown => t!("runtime.why_unknown"),
    }
    .into_owned()
}

/// That a pane was not opened for want of a box. That the machine makes none
/// is said only where the machine itself says so (finding N9).
pub fn not_opened(why: WhyNoBox, link: Option<&str>) -> String {
    let reason = reason(why, link);
    if why.is_machines() {
        t!("notice.no_box", reason = reason).into_owned()
    } else {
        t!("notice.box_failed", reason = reason).into_owned()
    }
}

/// Why this pane has no box, as the end of a sentence.
fn plain_reason(why: Option<PlainWhy>) -> String {
    match why {
        Some(PlainWhy::Chosen) => t!("runtime.why_chosen").into_owned(),
        // Only the machine's own reasons make a pane plain: none has a link.
        Some(PlainWhy::NoBox(why)) => reason(why, None),
        Some(PlainWhy::StartedSo) => t!("runtime.why_started_so").into_owned(),
        Some(PlainWhy::NotKnown) | None => t!("runtime.why_not_known").into_owned(),
    }
}

impl RuntimeState {
    /// What new panes on this machine get, as it really is: a box that is
    /// set and cannot be made is none.
    pub fn holds(&self) -> String {
        let reason = |why| reason(why, self.link.as_deref());
        match (self.set, self.no_box) {
            (PaneRuntime::Box, None) => t!("runtime.new_box").into_owned(),
            (PaneRuntime::Box, Some(why)) if why.is_machines() => {
                t!("runtime.new_cannot", reason = reason(why)).into_owned()
            }
            // Not the machine's word: no pane opens without a box for it.
            (PaneRuntime::Box, Some(why)) => {
                t!("runtime.new_refused", reason = reason(why)).into_owned()
            }
            (PaneRuntime::Plain, _) => t!("runtime.new_plain").into_owned(),
        }
    }

    /// One line for every open pane without a box, and one that says so
    /// where there is none. Never left out.
    pub fn without_box(&self) -> Vec<String> {
        let plain: Vec<&PaneRunsIn> = self
            .panes
            .iter()
            .filter(|one| one.runtime == PaneRuntime::Plain)
            .collect();
        if plain.is_empty() {
            return vec![t!("runtime.all_boxed").into_owned()];
        }
        plain
            .into_iter()
            .map(|one| {
                let reason = plain_reason(one.why);
                t!("runtime.pane_without", pane = one.pane.0, reason = reason).into_owned()
            })
            .collect()
    }

    /// Whether the user can be offered a box for new panes.
    pub fn can_box(&self) -> bool {
        self.no_box.is_none()
    }
}

/// Which of the programs Mimir starts itself, outside every box, a program of
/// the user could replace, its own among them; or that there is none. `loose`
/// are those of them that a program in a box can replace too: a link of the
/// user's leads to them, and no box holds a link.
pub fn replaceable(programs: &[PathBuf], loose: &[PathBuf]) -> String {
    if programs.is_empty() {
        return t!("runtime.programs_safe").into_owned();
    }
    let named = |programs: &[PathBuf]| {
        let programs = programs.iter().map(|one| one.display().to_string());
        programs.collect::<Vec<_>>().join(", ")
    };
    let mut said = t!("runtime.programs_replaceable", programs = named(programs)).into_owned();
    if !loose.is_empty() {
        said.push(' ');
        said.push_str(&t!("runtime.programs_loose", programs = named(loose)));
    }
    said
}

/// What stands under it whatever is set: what a box does not hold, and what
/// does not work in one. `display`: a display is there whose server also
/// listens where no box can hide it.
pub fn always(display: bool) -> Vec<String> {
    let mut said = vec![
        t!("runtime.differs").into_owned(),
        t!("runtime.ends_with_it").into_owned(),
        t!("runtime.not_held").into_owned(),
    ];
    if display {
        said.push(t!("runtime.not_held_display").into_owned());
    }
    said
}
