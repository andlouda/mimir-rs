//! Why a question offers no answer that lasts (`docs/SPEC.md`, "Warum es nur
//! Einmal gibt").
//!
//! A question that offers "once" and "no" alone leaves the user to guess
//! whether that is a fault, something they switched, or how it always is (the
//! owner, 30 December 2026, about a `curl`). The gate knows, so it says so with
//! the question, and the window writes it into the text above the answers.
//! It is said only; nothing is decided here.

use mimir_proto::control::Tool;

use super::{Gate, Judged, Offer};

/// Why a question offers once and no, and nothing that lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OnceWhy {
    /// The approvals rest because rights entries wait for the vault.
    Vault,
    /// The approvals rest because the user has them rest.
    Rest,
    /// The judge found something in it that asks every time.
    Danger,
    /// The command is no simple one: chained, redirected, or not read whole.
    NotSimple,
    /// What the tool does asks every time, whatever it is called with.
    EveryTime,
    /// The pane is in auto mode, and this is on the list that asks there too.
    /// The call is answered already; a yes is for one later run of it.
    AutoList,
}

impl OnceWhy {
    /// Every reason there is.
    pub const ALL: [OnceWhy; 6] = [
        OnceWhy::Vault,
        OnceWhy::Rest,
        OnceWhy::Danger,
        OnceWhy::NotSimple,
        OnceWhy::EveryTime,
        OnceWhy::AutoList,
    ];
}

/// What the question says about offering once alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OnlyOnce {
    pub why: OnceWhy,
    /// The very command would run unasked if the user put the pane into auto
    /// mode: nothing in it is on the list that asks there too.
    pub auto_mode_would: bool,
}

impl Gate {
    /// What to say of a question that offers `offer`; `None` where it offers
    /// more than once. `rests`: the approvals did not count when it was put.
    pub(super) fn only_once(
        &self,
        tool: &Tool,
        judged: Option<&Judged>,
        offer: Offer,
        rests: bool,
    ) -> Option<OnlyOnce> {
        if offer != Offer::Once {
            return None;
        }
        let has_danger = judged.is_some_and(|judged| !judged.check.dangers.is_empty());
        let is_simple = judged.is_some_and(|judged| judged.may_rule);
        let why = match tool {
            _ if has_danger => OnceWhy::Danger,
            Tool::RunCommand { .. } if !is_simple => OnceWhy::NotSimple,
            Tool::RunCommand { .. } => self.why_they_rest(),
            // A tool that asks every time does so with the approvals as well.
            _ if super::asks_every_time(tool) => OnceWhy::EveryTime,
            _ if rests => self.why_they_rest(),
            _ => OnceWhy::EveryTime,
        };
        // Where the approvals rest, auto mode rests with them.
        let auto_mode_would = !rests && judged.is_some_and(|judged| judged.auto_would);
        Some(OnlyOnce {
            why,
            auto_mode_would,
        })
    }

    fn why_they_rest(&self) -> OnceWhy {
        if self.seal_state().waits_for_vault() {
            OnceWhy::Vault
        } else {
            OnceWhy::Rest
        }
    }
}
