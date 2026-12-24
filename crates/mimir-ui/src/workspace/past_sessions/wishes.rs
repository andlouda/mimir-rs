//! How long a wish to resume a session lasts, and what becomes of one
//! whose pane cannot take the line: one that waits at a question has its
//! time, and one whose pane on a host took text before the line (a
//! password to `ssh`) goes on to one more pane (docs/SPEC.md, "Seite
//! Sitzungen", "Das Pane" and "Nur in eine Shell, die wartet"; finding
//! R3-M6 of the review of 25 December 2026).

use std::time::{Duration, Instant};

use gpui::Context;
use mimir_proto::{PaneId, Request, Response};
use rust_i18n::t;

use super::super::Workspace;
use super::{Past, Wanted};

/// How long, and how often, the window asks the core to type the command
/// that resumes a session while the shell of its pane does not wait yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patience {
    /// How long to rest between two tries at first.
    pub fast_every: Duration,
    /// For how long the tries come that fast.
    pub fast_for: Duration,
    /// How long to rest between two tries after that.
    pub slow_every: Duration,
    /// After how long in all the window gives up: by the clock, from the
    /// moment the wish began, with the time the core takes to answer.
    pub all: Duration,
}

impl Default for Patience {
    /// Every half second for ten seconds, then every two seconds, for two
    /// minutes in all: a login with a password takes that long.
    fn default() -> Self {
        Self {
            fast_every: Duration::from_millis(500),
            fast_for: Duration::from_secs(10),
            slow_every: Duration::from_secs(2),
            all: Duration::from_secs(120),
        }
    }
}

impl Patience {
    /// How long to rest before the next try, this long after the wish
    /// began; `None` once the time is over. Never beyond the end of it.
    pub(super) fn rest_after(&self, passed: Duration) -> Option<Duration> {
        let left = self.all.checked_sub(passed).filter(|left| !left.is_zero())?;
        let rest = if passed < self.fast_for {
            self.fast_every
        } else {
            self.slow_every
        };
        Some(rest.min(left))
    }
}

/// What the loop of a wish does next.
pub(super) enum Step<T> {
    Ask(T),
    Park,
    End,
}

impl Past {
    /// Whether the wish with this number, which the core has just refused
    /// for good, goes on to one more pane: the user typed into its pane on
    /// a host while it stood, it is the user's own, and it is not such a
    /// further try itself.
    pub(super) fn goes_on_after_text(&self, pane: PaneId, number: u64) -> bool {
        self.typing.get(&pane).is_some_and(|wish| {
            wish.number == number && wish.typed && !wish.by_client && !wish.second
        })
    }
}

impl Workspace {
    /// A wish that waits at a pane for the user's answer to what the pane
    /// asks has the time of a wish and no more, counted from now: an
    /// answer half an hour later opens its pane and starts no session. The
    /// notice says so when the time is over.
    pub(super) fn end_parked_wish_in_time(
        &mut self,
        pane: PaneId,
        number: u64,
        cx: &mut Context<Self>,
    ) {
        let patience = self.past.patience;
        let clock = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            clock.timer(patience.all).await;
            let _ = this.update(cx, |this, cx| {
                let waits = this
                    .past
                    .typing
                    .get(&pane)
                    .is_some_and(|wish| wish.number == number && wish.parked);
                if waits {
                    this.past.typing.remove(&pane);
                    this.notice =
                        Some(t!("notice.resume_question_late", pane = pane.0).into_owned());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The core took no line for `pane` because the user had typed there:
    /// on a host that was most likely the password `ssh` asked for in the
    /// pane. The window does not send the user back to the page. It waits
    /// until the shell of that pane waits at its prompt, as the host can
    /// prove (the login is over and the connection stands), and then opens
    /// exactly one more pane on the way every pane of the profile opens and
    /// resumes there. Within the time of the wish, counted from `began`;
    /// the wish stays at `pane` meanwhile, so that nothing takes its place,
    /// and ends with it.
    pub(super) fn resume_in_one_more_pane(
        &mut self,
        pane: PaneId,
        number: u64,
        began: Instant,
        cx: &mut Context<Self>,
    ) {
        let said = move |this: &mut Self, cx: &mut Context<Self>| {
            this.notice = Some(t!("notice.resume_typed_first", pane = pane.0).into_owned());
            cx.notify();
        };
        let (Some(profile), Some(window)) =
            (self.pane_profiles.get(&pane).cloned(), self.past.window)
        else {
            self.past.typing.remove(&pane);
            return said(self, cx);
        };
        let patience = self.past.patience;
        let clock = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let ready = loop {
                let Some(rest) = patience.rest_after(clock.now().duration_since(began)) else {
                    break false;
                };
                let asked = this.update(cx, |this, _| {
                    this.past
                        .is_current(pane, number)
                        .then(|| this.client.send(Request::ShellWaits { pane }))
                });
                // The wish ended or went elsewhere: nothing to say.
                let Ok(Some(answer)) = asked else {
                    return;
                };
                if matches!(answer.await, Response::ShellWaits { waits: Some(true) }) {
                    break true;
                }
                clock.timer(rest).await;
            };
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    if !this.past.is_current(pane, number) {
                        return;
                    }
                    let Some(wish) = this.past.typing.remove(&pane) else {
                        return;
                    };
                    if !ready {
                        return said(this, cx);
                    }
                    this.past.next = Some(Wanted {
                        again: true,
                        ..wish.wanted
                    });
                    this.connect(profile, window, cx);
                    // Not taken: no connect began for it.
                    if this.past.next.take().is_some() {
                        return said(this, cx);
                    }
                    this.notice =
                        Some(t!("notice.resume_one_more_pane", pane = pane.0).into_owned());
                    cx.notify();
                });
            });
        })
        .detach();
    }
}
